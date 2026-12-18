// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: the tests fake browser globals (EventSource, claude) and reach a private poll.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { openFeed, UnavailableSiteAsset } from '../../examples/golf-feed.js';

const item = { id: 0, tool: 'build', started: 1, about: 'Built a bracket' };
const record = (id: number, type: string, data: object) => ({ id, schema: 1, type, data });
const records = [
  record(1, 'state_changed', { activities: [] }),
  record(2, 'activity_started', { activity: item }),
  record(3, 'activity_phase', { activity: 0, phase: 'script' }),
  record(4, 'content_posted', { name: 'findings', version: 2, value: { text: 'Fits' } }),
];
const json = (value: object) =>
  new Response(JSON.stringify(value), { headers: { 'Content-Type': 'application/json' } });
const sha = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex');
const wait = async (predicate: () => boolean) => {
  for (let i = 0; i < 50 && !predicate(); i++)
    await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(predicate(), 'feed did not update');
};

// The Site's event cursor is separate from the golf progress id; artifact document ids are strings.
test('feed_gives_same_state_on_three_hosts and feed_applies_posts', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  const oldClaude = (globalThis as any).claude;
  let stream: any, notify: any;
  const docs = [
    {
      id: 'send-1',
      data: () =>
        Object.freeze({
          generation: 'run',
          order: '001',
          records: records.map((r) =>
            Object.freeze({
              ...r,
              id: `run:p:${r.id}`,
              data: Object.freeze({ ...r.data, progress_id: r.id }),
            }),
          ),
        }),
    },
  ];
  try {
    (globalThis as any).EventSource = class {
      static OPEN = 1;
      onopen?: () => void;
      listeners = new Map();
      constructor(_url: string) {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({
            onSnapshot: (fn: any) => {
              notify = fn;
              return () => {};
            },
          }),
        }),
      }),
    };
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state')) return json({ activities: [], progress_id: 0 });
      if (url.endsWith('/api/events?from=latest_snapshot&page=1&pose=1'))
        return json({
          events: records.map((r, i) => ({ ...r, id: `run:p:${r.id}`, cursor: i + 1 })),
          has_more: false,
        });
      if (url.endsWith('/state.json')) return new Response('', { status: 404 });
      throw Error(`unexpected URL ${url}`);
    };
    const local = await openFeed({ host: 'local', base: 'https://example.test/viewer/' });
    const site = await openFeed({ host: 'site', base: 'https://example.test/' });
    const artifact = await openFeed({ host: 'artifact', base: 'https://example.test/viewer/' });
    await wait(() => Boolean(notify));
    notify({ docs });
    await wait(() => artifact.state.progress_id === 4 && site.state.progress_id === 4);
    for (const feed of [local, site, artifact]) {
      if (feed === local)
        for (const r of records) stream.listeners.get('progress')({ data: JSON.stringify(r) });
      assert.equal(feed.state.activities[0].about, 'Built a bracket');
      assert.equal(feed.state.activities[0].phase, 'script');
      assert.deepEqual(feed.state.posts.get('findings:2'), { value: { text: 'Fits' }, version: 2 });
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
    (globalThis as any).claude = oldClaude;
  }
});

test('unknown_record_type_is_ignored, gap_sets_missing, and feed_applies_posts clear', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let requests = 0,
    stream: any;
  try {
    globalThis.fetch = async () => {
      requests++;
      return json({ activities: [], progress_id: 0 });
    };
    (globalThis as any).EventSource = class {
      static OPEN = 1;
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    send(record(1, 'content_posted', { name: 'note', value: false }));
    send(record(2, 'newer_record', {}));
    assert.equal(feed.state.progress_id, 2);
    assert.equal(requests, 1, 'unknown records do not reload the snapshot');
    send(record(3, 'content_posted', { name: 'note', cleared: true }));
    assert.equal(feed.state.posts.size, 0);
    send(record(5, 'activity_started', { activity: item }));
    assert.equal(feed.status.missing, true);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('a saved Site snapshot stays visible until the Worker catches up', async () => {
  const oldFetch = globalThis.fetch;
  let latest = false;
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json'))
        return json({ activities: [{ ...item, about: 'Saved' }], progress_id: 5 });
      if (url.includes('/api/events?from=latest_snapshot'))
        return json({
          events: [
            {
              ...record(1, 'state_changed', { activities: [], progress_id: 1 }),
              id: 'run:p:1',
              cursor: 1,
            },
            {
              ...record(2, 'activity_started', { activity: { ...item, about: 'Old' } }),
              id: 'run:p:2',
              cursor: 2,
            },
          ],
          has_more: false,
        });
      if (url.includes('/api/events?after=2'))
        return json({
          events: latest
            ? [
                {
                  ...record(6, 'activity_updated', { activity: { ...item, about: 'New' } }),
                  id: 'run:p:6',
                  cursor: 3,
                },
              ]
            : [],
          has_more: false,
        });
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    assert.equal(feed.state.activities[0].about, 'Saved');
    assert.equal(feed.status.kind, 'not-live');
    latest = true;
    // A missing record requires a fresh checkpoint, not a claim that the Worker is current.
    await (feed as any).sitePoll();
    assert.equal(feed.status.missing, true);
    assert.equal(feed.status.kind, 'catching-up');
    assert.equal(feed.state.activities[0].about, 'Saved');
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('Site seed from a new generation replaces old state', async () => {
  const oldFetch = globalThis.fetch;
  let next = false;
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json')) return new Response('', { status: 404 });
      if (url.includes('/api/events?from=latest_snapshot'))
        return json({
          events: [
            {
              cursor: 1,
              id: 'old:seed:1',
              schema: 1,
              type: 'state_changed',
              data: { activities: [item], progress_id: 1 },
            },
          ],
          has_more: false,
        });
      if (url.includes('/api/events?after=1'))
        return json({
          events: next
            ? [
                {
                  cursor: 2,
                  id: 'new:seed:1',
                  schema: 1,
                  type: 'state_changed',
                  data: { activities: [{ ...item, about: 'New run' }], progress_id: 1 },
                },
              ]
            : [],
          has_more: false,
        });
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    next = true;
    await (feed as any).sitePoll();
    assert.equal(feed.state.generation, 'new');
    assert.equal(feed.state.activities.length, 1);
    assert.equal(feed.state.activities[0].about, 'New run');
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('site_subfolder_finds_endpoints', async () => {
  const oldFetch = globalThis.fetch;
  const urls: string[] = [];
  try {
    globalThis.fetch = async (input) => {
      urls.push(String(input));
      return json({ events: [], has_more: false });
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    await wait(() => urls.some((url) => url.includes('/api/events')));
    assert.ok(urls.includes('https://example.test/api/events?from=latest_snapshot&page=1&pose=1'));
    assert.ok(!urls.some((url) => url.includes('/parts/review/api/')));
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('project overlay fetch passes cancellation through every artifact piece', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  const bytes = new Uint8Array([1, 2]);
  const signal = new AbortController().signal;
  const seen: AbortSignal[] = [];
  try {
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({ onSnapshot: () => () => {} }),
        }),
      }),
    };
    globalThis.fetch = async (_input, init) => {
      seen.push(init?.signal as AbortSignal);
      return new Response(
        Buffer.from(bytes.subarray(seen.length - 1, seen.length)).toString('base64'),
      );
    };
    const feed = await openFeed({ host: 'artifact' });
    const path = '/golf/geometry/overlay.golf-transfer';
    (feed as any).register({
      kind: 'project_geometry',
      path,
      sha256: sha(bytes),
      bytes: 2,
      assets: ['one', 'two'],
      pieces: [0, 1].map((i) => ({
        sha256: sha(bytes.subarray(i, i + 1)),
        bytes: 1,
      })),
    });
    assert.deepEqual(await feed.projectGeometry(path, signal), bytes);
    assert.deepEqual(seen, [signal, signal]);
    const controller = new AbortController();
    let calls = 0;
    globalThis.fetch = async () => {
      calls++;
      controller.abort();
      return new Response(Buffer.from(bytes.subarray(0, 1)).toString('base64'));
    };
    await assert.rejects(feed.projectGeometry(path, controller.signal), /cancelled/);
    assert.equal(calls, 1, 'cancellation must prevent the second piece fetch');
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('feed_model_bytes_checked', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  let notify: any;
  const bytes = new Uint8Array([1, 2, 3]);
  try {
    globalThis.fetch = async () => new Response(Buffer.from(bytes).toString('base64'));
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({
            onSnapshot: (fn: any) => {
              notify = fn;
              return () => {};
            },
          }),
        }),
      }),
    };
    const feed = await openFeed({ host: 'artifact' });
    await wait(() => Boolean(notify));
    const entry = { kind: 'model', version: 1, asset: 'v1', sha256: sha(bytes), bytes: 3 };
    notify({
      docs: [
        {
          id: 'one',
          data: () =>
            Object.freeze({
              generation: 'a',
              order: '001',
              records: [
                { id: 'a:p:1', schema: 1, type: 'blob_registered', data: Object.freeze(entry) },
              ],
            }),
        },
      ],
    });
    await wait(() => feed.status.kind === 'live');
    assert.deepEqual(feed.model(1) instanceof Promise, true);
    assert.deepEqual(await feed.model(1), bytes);
    bytes[0] = 9;
    await assert.rejects(feed.model(1), /SHA-256/);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('Site model checks the content-addressed blob digest', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([1, 2, 3]);
  const digest = sha(bytes);
  try {
    globalThis.fetch = async (input) =>
      String(input).includes('/api/blobs/')
        ? new Response(bytes)
        : json({
            events: [
              {
                cursor: 1,
                id: 'run:seed:1',
                schema: 1,
                type: 'state_changed',
                data: { activities: [], progress_id: 1, blobs: { models: { 1: digest } } },
              },
            ],
            has_more: false,
          });
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    assert.deepEqual(await feed.model(1), bytes);
    bytes[0] = 4;
    await assert.rejects(feed.model(1), /SHA-256/);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('Site model asset failures can be retried without another event', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([1, 2, 3]);
  const digest = sha(bytes);
  let failed = true;
  try {
    globalThis.fetch = async (input) => {
      if (String(input).includes('/api/blobs/')) {
        if (failed) return new Response('', { status: 503 });
        return new Response(bytes);
      }
      return json({
        events: [
          {
            ...artifactRecord(1, 'state_changed', {
              activities: [],
              blobs: { models: { 1: digest } },
            }),
            cursor: 1,
          },
        ],
        has_more: false,
      });
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    try {
      await assert.rejects(feed.model(1), UnavailableSiteAsset);
      failed = false;
      assert.deepEqual(await feed.model(1), bytes);
      bytes[0] = 9;
      await assert.rejects(feed.model(1), /SHA-256/);
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('signed_out_status_and_snapshot', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  try {
    (globalThis as any).claude = { use: async () => null };
    globalThis.fetch = async () =>
      json({
        activities: [{ ...item, about: 'Offline', finished: 2 }],
        progress_id: 1,
        made: 42,
      });
    const feed = await openFeed({ host: 'artifact', base: 'https://example.test/' });
    assert.equal(feed.status.kind, 'signed-out');
    assert.equal(feed.status.snapshotMadeAt, 42);
    assert.equal(feed.state.activities[0].about, 'Offline');
    assert.equal(feed.state.activities.length, 1);
    await assert.rejects(feed.model(1), /not available/);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

// ArtifactData returns frozen documents. No test should mutate a document between snapshots.
const frozen = <T>(value: T): T => {
  if (value && typeof value === 'object') {
    for (const child of Object.values(value)) frozen(child);
    Object.freeze(value);
  }
  return value;
};
const artifactRecord = (id: number, type: string, data: object, generation = 'g') => ({
  id: `${generation}:p:${id}`,
  schema: 1,
  type,
  data: { progress_id: id, ...data },
});
const artifactDoc = (order: string, entries: object[], generation = 'g') => ({
  id: order,
  data: () => frozen(structuredClone({ order, generation, records: entries })),
});

async function withArtifact(
  check: (
    feed: Awaited<ReturnType<typeof openFeed>>,
    send: (...docs: object[]) => Promise<void>,
    subscriptions: string[],
  ) => Promise<void>,
) {
  const oldClaude = (globalThis as any).claude;
  let notify: (snapshot: object) => void = () => {
    throw Error('no subscription');
  };
  const subscriptions: string[] = [];
  try {
    (globalThis as any).claude = {
      use: async (name: string) => {
        subscriptions.push(name);
        return {
          collection(collection: string) {
            subscriptions.push(collection);
            return {
              orderBy(field: string) {
                subscriptions.push(field);
                return {
                  onSnapshot(callback: (snapshot: object) => void) {
                    notify = callback;
                    return () => {};
                  },
                };
              },
            };
          },
        };
      },
    };
    const feed = await openFeed({ host: 'artifact', base: 'https://example.test/' });
    try {
      const send = async (...docs: object[]) => {
        notify({ docs });
        await (feed as any).queue;
      };
      await check(feed, send, subscriptions);
    } finally {
      feed.close();
    }
  } finally {
    (globalThis as any).claude = oldClaude;
  }
}

test('a checkpoint can restore exploration separately without a progress gap', async () => {
  await withArtifact(async (feed, send) => {
    const start = artifactDoc('1', [artifactRecord(9, 'state_changed', { activities: [] })]);
    const extra = artifactDoc('2', [
      {
        id: 'g:checkpoint:9:10:exploration',
        schema: 1,
        type: 'exploration_history',
        data: { exploration: [{ id: 8, kind: 'capture' }] },
      },
    ]);
    const pick = artifactDoc('3', [artifactRecord(10, 'exploration', { id: 10, kind: 'pick' })]);
    await send(start, extra);
    assert.equal(feed.state.progress_id, 9);
    await send(start, extra, pick);
    await send(start, extra, pick);
    assert.deepEqual(feed.state.exploration, [
      { id: 8, kind: 'capture' },
      { id: 10, kind: 'pick' },
    ]);
    assert.equal(feed.status.missing, false);
  });
});

test('artifact records apply once, report gaps and missing updates, then replace a generation', async () => {
  await withArtifact(async (feed, send, subscriptions) => {
    assert.deepEqual(subscriptions, ['db', 'golf_sends', 'order']);
    let changes = 0;
    feed.subscribe((_, change) => {
      if (change.type !== 'status') changes++;
    });
    const first = artifactDoc('1', [
      artifactRecord(1, 'state_changed', { activities: [] }),
      artifactRecord(2, 'activity_started', { activity: { id: 0, about: 'Old' } }),
      artifactRecord(3, 'activity_finished', { activity: { id: 1, finished: 1 } }),
    ]);
    await send(first);
    assert.equal(feed.state.activities.length, 2);
    const applied = changes;
    await send(
      first,
      artifactDoc('2', [
        artifactRecord(3, 'activity_finished', { activity: { id: 1, finished: 1 } }),
      ]),
    );
    assert.equal(changes, applied, 'a duplicate send cannot replay progress');
    assert.equal(feed.state.activities.length, 2);
    const gap = artifactDoc('3', [
      artifactRecord(7, 'activity_phase', { activity: 0, phase: 'script' }),
    ]);
    await send(first, gap);
    assert.equal(feed.status.missing, true);
    const checkpoint = artifactDoc('4', [artifactRecord(8, 'state_changed', { activities: [] })]);
    await send(first, gap, checkpoint);
    assert.equal(feed.status.missing, false);
    const omitted = artifactDoc('4a', [
      artifactRecord(9, 'record_omitted', {
        original_type: 'activity_started',
        reason: 'too large',
      }),
    ]);
    await send(first, gap, checkpoint, omitted);
    assert.equal(feed.status.missing, true);
    const truncated = artifactDoc('4b', [
      artifactRecord(10, 'state_changed', { activities: [], truncated: true }),
    ]);
    await send(first, gap, checkpoint, omitted, truncated);
    assert.equal(feed.status.missing, true);
    await send(
      first,
      artifactDoc(
        '5',
        [artifactRecord(1, 'state_changed', { activities: [{ id: 0, about: 'New' }] }, 'h')],
        'h',
      ),
    );
    assert.equal(feed.state.activities[0].about, 'New');
    assert.equal(feed.state.progress_id, 1);
    assert.equal(feed.status.missing, false);
    assert.equal((feed as any).previous, true);
  });
});

test('a late frozen checkpoint is replayed before later artifact progress', async () => {
  await withArtifact(async (feed, send) => {
    const later = artifactDoc('2', [
      artifactRecord(3, 'activity_started', { activity: { id: 1, about: 'New' } }),
    ]);
    await send(later);
    assert.equal(feed.status.missing, true);
    const checkpoint = artifactDoc('1', [
      artifactRecord(2, 'state_changed', { activities: [{ id: 0, about: 'Old' }] }),
    ]);
    await send(later, checkpoint);
    assert.deepEqual(
      feed.state.activities.map((item: any) => item.about),
      ['Old', 'New'],
    );
    assert.equal(feed.state.progress_id, 3);
    assert.equal(feed.status.missing, false);
  });
});

test('a late frozen activity start replays an earlier rejected phase only once', async () => {
  await withArtifact(async (feed, send) => {
    const phase = artifactDoc('2', [
      artifactRecord(2, 'activity_phase', { activity: 5, phase: 'script' }),
    ]);
    await send(phase);
    const started = artifactDoc('1', [
      artifactRecord(1, 'activity_started', { activity: { id: 5, about: 'Ready' } }),
    ]);
    await send(phase, started);
    assert.equal(feed.state.activities[0].phase, 'script');
    let changes = 0;
    feed.subscribe(() => changes++);
    await send(phase, started);
    assert.equal(changes, 1, 'unchanged snapshots only notify status, not progress');
    assert.equal(feed.state.activities.length, 1);
  });
});

test('a corrected frozen asset retries without replaying progress', async () => {
  await withArtifact(async (feed, send) => {
    const entries = (asset: string) => [
      artifactRecord(1, 'activity_started', { activity: { id: 0, about: 'Once' } }),
      artifactRecord(2, 'blob_registered', { kind: 'model', version: 3, asset }),
    ];
    await send(artifactDoc('1', entries('@upload:0')));
    let progress = 0;
    const retried: unknown[] = [];
    feed.subscribe((_, change) => {
      if (change.type === 'activity_started') progress++;
      if (change.type === 'blob_registered') retried.push(change.data?.version);
    });
    await send(artifactDoc('1', entries('asset-3')));
    assert.equal((feed as any).blobs.models.get('3').asset, 'asset-3');
    assert.deepEqual(retried, [3]);
    assert.equal(progress, 0);
    assert.equal(feed.state.activities.length, 1);
  });
});

test('artifact assets reject placeholders, bad checksums and wrong bytes', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([1, 2, 3, 4]);
  const urls: string[] = [];
  try {
    globalThis.fetch = async (url) => {
      urls.push(String(url));
      return new Response(Buffer.from(bytes).toString('base64'));
    };
    await withArtifact(async (feed, send) => {
      const blob = (id: number, asset: string, checksum: string, size = 4) =>
        artifactDoc(String(id), [
          artifactRecord(id, 'blob_registered', {
            kind: 'model',
            version: id,
            asset,
            bytes: size,
            sha256: checksum,
          }),
        ]);
      await send(blob(1, '@upload:0', sha(bytes)));
      await assert.rejects(feed.model(1), /not available|not uploaded/);
      assert.deepEqual(urls, []);
      await send(blob(1, 'asset-one', sha(bytes)));
      assert.deepEqual(await feed.model(1), bytes);
      await send(blob(1, 'asset-one', sha(bytes), 5));
      await assert.rejects(feed.model(1), /size/);
      await send(blob(2, 'asset-two', '0'.repeat(64)));
      await assert.rejects(feed.model(2), /SHA-256/);
      assert.deepEqual(urls, ['/_blob/asset-one', '/_blob/asset-one', '/_blob/asset-two']);
    });
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('Site retries failed event blobs from the same cursor and rejects older snapshots', async () => {
  const oldFetch = globalThis.fetch;
  const oldClock = (globalThis as any).__liveClock;
  let recovery = false;
  let failure = true;
  const requests: string[] = [];
  const digest = sha(new TextEncoder().encode(JSON.stringify({ activity: 0, phase: 'solve' })));
  try {
    (globalThis as any).__liveClock = { setTimeout: () => 1, clearTimeout() {} };
    globalThis.fetch = async (input) => {
      const url = String(input);
      requests.push(url);
      if (url.endsWith('/state.json'))
        return json({ activities: [{ ...item, about: 'Snapshot' }], progress_id: 5 });
      if (url.endsWith('/api/events?from=latest_snapshot&page=1&pose=1'))
        return json({
          events: [
            {
              ...artifactRecord(1, 'state_changed', { activities: [] }),
              cursor: 1,
            },
            {
              ...artifactRecord(2, 'activity_started', { activity: { ...item, about: 'Plate' } }),
              cursor: 2,
            },
            { ...artifactRecord(3, 'activity_phase', { activity: 0, phase: 'script' }), cursor: 3 },
            {
              ...artifactRecord(4, 'content_posted', {
                name: 'note',
                value: 'live',
              }),
              cursor: 4,
            },
          ],
          has_more: false,
        });
      if (url.endsWith('/api/events?after=4&page=1&pose=1'))
        return json({
          events: recovery
            ? [
                {
                  ...artifactRecord(5, 'activity_phase', { event_data_sha256: digest }),
                  cursor: 5,
                },
              ]
            : [],
          has_more: false,
        });
      if (url.endsWith(`/api/blobs/${digest}`)) {
        if (failure) return new Response('', { status: 503 });
        return json({ activity: 0, phase: 'solve' });
      }
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    try {
      assert.equal(feed.state.activities[0].about, 'Snapshot');
      assert.equal(feed.status.kind, 'not-live');
      recovery = true;
      await assert.rejects((feed as any).sitePoll(), /503/);
      assert.equal((feed as any).cursor, 4);
      failure = false;
      await (feed as any).sitePoll();
      assert.equal(feed.state.activities[0].about, 'Plate');
      assert.equal(feed.state.activities[0].phase, 'solve');
      assert.equal(feed.state.posts.get('note')?.value, 'live');
      assert.equal(feed.status.kind, 'live');
      const before = feed.state.progress_id;
      await (feed as any).siteSnapshot();
      assert.equal(feed.state.progress_id, before);
      assert.equal(
        requests.filter((url) => url.endsWith('/api/events?after=4&page=1&pose=1')).length,
        2,
      );
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).__liveClock = oldClock;
  }
});

test('local feed applies numbered activity once; gaps and resets reload the snapshot', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  const streams: any[] = [];
  let reloads = 0;
  try {
    globalThis.fetch = async () => {
      reloads++;
      return json({
        progress_id: reloads === 1 ? 10 : 20,
        activities: [],
      });
    };
    (globalThis as any).EventSource = class {
      static OPEN = 1;
      readyState = 0;
      listeners = new Map<string, (event?: any) => void>();
      url: string;
      constructor(url: string) {
        this.url = url;
        streams.push(this);
      }
      addEventListener(name: string, fn: (event?: any) => void) {
        this.listeners.set(name, fn);
      }
      send(name: string, data?: object) {
        this.listeners.get(name)?.({ data: JSON.stringify(data) });
      }
      close() {
        this.readyState = 2;
      }
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    try {
      const progress = (id: number, type: string, data: object) =>
        streams.at(-1).send('progress', record(id, type, data));
      progress(11, 'activity_started', { activity: { id: 2 } });
      progress(12, 'activity_phase', { activity: 2, phase: 'Solving' });
      progress(12, 'activity_phase', { activity: 2, phase: 'duplicate' });
      assert.equal(feed.state.activities[0].phase, 'Solving');
      // A step sends only the targets that changed; each replaces the one of its name.
      const queued = { target: 'leg', state: 'queued' };
      progress(13, 'activity_targets', {
        activity: 2,
        targets: [queued, { ...queued, target: 'top' }],
      });
      progress(14, 'activity_targets', {
        activity: 2,
        targets: [{ target: 'top', state: 'built' }],
      });
      assert.deepEqual(
        feed.state.activities[0].targets?.map((t: any) => `${t.target} ${t.state}`),
        ['leg queued', 'top built'],
      );
      progress(15, 'activity_finished', { activity: { id: 2, finished: 1 } });
      progress(16, 'activity_updated', { activity: { id: 2, finished: 2 } });
      assert.equal(feed.state.activities.length, 1);
      assert.equal(feed.state.activities[0].phase, null);
      progress(17, 'activity_targets', { activity: 2, targets: [queued] });
      assert.equal(feed.state.activities[0].targets, undefined, 'a finished run keeps its record');
      streams.at(-1).send('progress', { type: 'viewer_status', data: { viewer_connected: false } });
      assert.equal(feed.state.viewer_connected, false);
      assert.equal(reloads, 1);
      progress(20, 'activity_started', { activity: { id: 3 } });
      await wait(() => reloads === 2 && streams.length === 2);
      assert.equal(feed.state.progress_id, 20);
      streams.at(-1).send('reset');
      await wait(() => reloads === 3 && streams.length === 3);
      assert.equal(streams.at(-1).url, 'https://example.test/events?after=20');
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('feed.file reads and verifies local posts, including versioned posts and unknown records', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  const bytes = new Uint8Array([1, 2, 3]);
  const digest = sha(bytes);
  const urls: string[] = [];
  let stream: any;
  try {
    globalThis.fetch = async (input) => {
      urls.push(String(input));
      if (String(input).endsWith('/state')) return json({ activities: [], progress_id: 0 });
      return new Response(bytes);
    };
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/view/' });
    try {
      const seen: string[] = [];
      feed.subscribe((_, change) => seen.push(change.type));
      const send = (id: number, type: string, data: object) =>
        stream.listeners.get('progress')({ data: JSON.stringify(record(id, type, data)) });
      send(1, 'content_posted', {
        name: 'simulation',
        value: { file: { sha256: digest, bytes: 3 } },
      });
      send(2, 'content_posted', {
        name: 'simulation',
        version: 2,
        value: { file: { sha256: digest, bytes: 3 } },
      });
      send(3, 'future_record', {});
      assert.ok(seen.includes('future_record'));
      assert.deepEqual(await feed.file('simulation'), bytes);
      assert.deepEqual(await feed.file('simulation', 2), bytes);
      assert.ok(urls.includes(`https://example.test/view/files/${digest}`));
      await assert.rejects(feed.file('missing'), /post missing/i);
      bytes[0] = 9;
      await assert.rejects(feed.file('simulation'), /SHA-256/);
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('feed.file uses Site live blobs and static snapshot paths', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([4, 5, 6]);
  const digest = sha(bytes);
  const post = { name: 'simulation', value: { file: { sha256: digest, bytes: 3 } } };
  for (const saved of [false, true]) {
    const urls: string[] = [];
    try {
      globalThis.fetch = async (input) => {
        const url = String(input);
        urls.push(url);
        if (url.endsWith('/state.json'))
          return saved
            ? json({
                activities: [],
                progress_id: 2,
                posts: [post],
                blobs: [{ kind: 'file', sha256: digest, bytes: 3, path: `files/${digest}` }],
              })
            : new Response('', { status: 404 });
        if (url.includes('/api/events?'))
          return json({
            events: saved
              ? []
              : [
                  { ...artifactRecord(1, 'state_changed', { activities: [] }), cursor: 1 },
                  { ...artifactRecord(2, 'content_posted', post), cursor: 2 },
                ],
            has_more: false,
          });
        return new Response(bytes);
      };
      const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
      try {
        assert.deepEqual(await feed.file('simulation'), bytes);
        assert.ok(urls.includes(`https://example.test/${saved ? 'files' : 'api/blobs'}/${digest}`));
        bytes[0] = 7;
        await assert.rejects(feed.file('simulation'), /SHA-256/);
        bytes[0] = 4;
        if (saved) {
          (feed as any).blobs.files.clear();
          await assert.rejects(feed.file('simulation'), /blob.*missing/i);
        }
      } finally {
        feed.close();
      }
    } finally {
      globalThis.fetch = oldFetch;
    }
  }
});

test('Site reset restores file blobs from the saved snapshot', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([6, 7]);
  const digest = sha(bytes);
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json'))
        return json({
          generation: 'saved',
          activities: [],
          progress_id: 4,
          posts: [{ name: 'sim', value: { file: { sha256: digest, bytes: 2 } } }],
          blobs: [{ kind: 'file', sha256: digest, bytes: 2, path: `files/${digest}` }],
        });
      if (url.includes('/api/events?')) return json({ events: [], has_more: false });
      if (url.endsWith(`/files/${digest}`)) return new Response(bytes);
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    try {
      (feed as any).siteReset();
      assert.deepEqual(await feed.file('sim'), bytes);
      await (feed as any).siteSnapshot();
      assert.deepEqual(await feed.file('sim'), bytes);
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('Site accepts a newer generation snapshot even with smaller progress', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([8]);
  const digest = sha(bytes);
  let newer = false;
  let resolveFetch!: (response: Response) => void;
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json'))
        return json({
          generation: newer ? 'new' : 'old',
          activities: [],
          progress_id: newer ? 1 : 100,
          posts: [{ name: newer ? 'new' : 'old', value: { file: { sha256: digest, bytes: 1 } } }],
          blobs: [{ kind: 'file', sha256: digest, bytes: 1, path: `files/${digest}` }],
        });
      if (url.includes('/api/events?')) return json({ events: [], has_more: false });
      if (url.endsWith(`/files/${digest}`))
        return new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        });
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    try {
      const pending = feed.file('old');
      await wait(() => resolveFetch !== undefined);
      newer = true;
      await (feed as any).siteSnapshot();
      resolveFetch(new Response(bytes));
      await assert.rejects(pending, /cancel/i);
      assert.equal(feed.state.generation, 'new');
      assert.equal(feed.state.progress_id, 1);
      await assert.rejects(feed.file('old'), /post.*missing/i);
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('artifact checkpoints keep file registrations, even when a blob ID repeats', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([5]);
  const digest = sha(bytes);
  try {
    globalThis.fetch = async () => new Response(Buffer.from(bytes).toString('base64'));
    await withArtifact(async (feed, send) => {
      const file = { kind: 'file', sha256: digest, bytes: 1, asset: 'asset' };
      const post = artifactRecord(1, 'content_posted', {
        name: 'sim',
        value: { file: { sha256: digest, bytes: 1 } },
      });
      const blob = (asset: string) => ({
        id: 'g:blob:1:0',
        schema: 1,
        type: 'blob_registered',
        data: { ...file, asset },
      });
      await send(artifactDoc('1', [blob('asset'), post]));
      await send(
        artifactDoc('1', [blob('asset'), post]),
        artifactDoc('2', [
          artifactRecord(2, 'state_changed', {
            activities: [],
            posts: [{ name: 'sim', value: { file: { sha256: digest, bytes: 1 } } }],
          }),
        ]),
      );
      assert.deepEqual(await feed.file('sim'), bytes);
      (feed as any).blobs.files.clear();
      await send(
        artifactDoc('1', [blob('asset'), post]),
        artifactDoc('2', [
          artifactRecord(2, 'state_changed', {
            activities: [],
            posts: [{ name: 'sim', value: { file: { sha256: digest, bytes: 1 } } }],
          }),
        ]),
        artifactDoc('3', [blob('asset')]),
      );
      assert.deepEqual(await feed.file('sim'), bytes);
    });
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('artifact file pieces and model/extras pieces verify every digest and the whole', async () => {
  const oldFetch = globalThis.fetch;
  const first = new Uint8Array([1, 2]);
  const second = new Uint8Array([3, 4]);
  const bytes = new Uint8Array([...first, ...second]);
  const assets: Record<string, Uint8Array> = { one: first, two: second };
  const urls: string[] = [];
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      urls.push(url);
      return assets[url.slice('/_blob/'.length)]
        ? new Response(Buffer.from(assets[url.slice('/_blob/'.length)]).toString('base64'))
        : new Response('', { status: 404 });
    };
    await withArtifact(async (feed, send) => {
      const parts = {
        assets: ['one', 'two'],
        pieces: [
          { sha256: sha(first), bytes: 2 },
          { sha256: sha(second), bytes: 2 },
        ],
        sha256: sha(bytes),
        bytes: 4,
        encoding: 'base64',
      };
      const entries = (file: object) =>
        artifactDoc('1', [
          { id: 'g:blob:1:0', schema: 1, type: 'blob_registered', data: { kind: 'file', ...file } },
          {
            id: 'g:blob:1:1',
            schema: 1,
            type: 'blob_registered',
            data: { kind: 'model', version: 2, ...parts },
          },
          {
            id: 'g:blob:1:2',
            schema: 1,
            type: 'blob_registered',
            data: { kind: 'extras', result: 'a', ...parts },
          },
          artifactRecord(1, 'content_posted', {
            name: 'sim',
            version: 3,
            value: { file: { sha256: sha(bytes), bytes: 4 } },
          }),
        ]);
      await send(entries(parts));
      assert.deepEqual(await feed.file('sim', 3), bytes);
      assert.deepEqual(await feed.model(2), bytes);
      assert.deepEqual(await feed.extras('a'), bytes);
      assert.deepEqual(urls.slice(0, 2), ['/_blob/one', '/_blob/two']);
      assets.two = new Uint8Array([3, 9]);
      await assert.rejects(feed.file('sim', 3), /piece 2 SHA-256/);
      assets.two = second;
      await send(entries({ ...parts, assets: ['one', '@upload:2'] }));
      await assert.rejects(feed.file('sim', 3), /piece 2.*not uploaded/);
      await send(entries({ ...parts, assets: ['one'] }));
      await assert.rejects(feed.file('sim', 3), /piece is missing/);
      assets.changed = new Uint8Array([9, 9]);
      await send(
        entries({
          ...parts,
          assets: ['one', 'changed'],
          pieces: [
            { sha256: sha(first), bytes: 2 },
            { sha256: sha(assets.changed), bytes: 2 },
          ],
        }),
      );
      await assert.rejects(feed.file('sim', 3), /SHA-256/);
      await send(entries({ ...parts, bytes: 5 }));
      await assert.rejects(feed.file('sim', 3), /size/);
      await send(
        entries({
          ...parts,
          sha256: sha(bytes),
          pieces: [
            { sha256: sha(first), bytes: 3 },
            { sha256: sha(second), bytes: 2 },
          ],
        }),
      );
      await assert.rejects(feed.file('sim', 3), /piece 1 size/);
    });
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('artifact single file assets and missing pieces', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([8, 9]);
  const digest = sha(bytes);
  try {
    globalThis.fetch = async (input) =>
      String(input) === '/_blob/one'
        ? new Response(Buffer.from(bytes).toString('base64'))
        : new Response('', { status: 404 });
    await withArtifact(async (feed, send) => {
      const post = artifactDoc('1', [
        {
          id: 'g:blob:1:0',
          schema: 1,
          type: 'blob_registered',
          data: { kind: 'file', sha256: digest, bytes: 2, asset: 'one', encoding: 'base64' },
        },
        artifactRecord(1, 'content_posted', {
          name: 'sim',
          value: { file: { sha256: digest, bytes: 2 } },
        }),
      ]);
      await send(post);
      assert.deepEqual(await feed.file('sim'), bytes);
      await send(
        artifactDoc('1', [
          {
            id: 'g:blob:1:0',
            schema: 1,
            type: 'blob_registered',
            data: {
              kind: 'file',
              sha256: digest,
              bytes: 2,
              assets: ['one', 'absent'],
              pieces: [
                { sha256: digest, bytes: 2 },
                { sha256: sha(new Uint8Array()), bytes: 0 },
              ],
            },
          },
          artifactRecord(1, 'content_posted', {
            name: 'sim',
            value: { file: { sha256: digest, bytes: 2 } },
          }),
        ]),
      );
      await assert.rejects(feed.file('sim'), /piece 2.*missing/i);
    });
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('artifact file loads stop and file registrations disappear on a new generation', async () => {
  const oldFetch = globalThis.fetch;
  const bytes = new Uint8Array([1]);
  const digest = sha(bytes);
  let resolveFetch!: (response: Response) => void;
  try {
    globalThis.fetch = async () =>
      new Promise<Response>((resolve) => {
        resolveFetch = resolve;
      });
    await withArtifact(async (feed, send) => {
      await assert.rejects(feed.file('sim'), /post.*missing/);
      const doc = artifactDoc('1', [
        artifactRecord(1, 'content_posted', {
          name: 'sim',
          value: { file: { sha256: digest, bytes: 1 } },
        }),
      ]);
      await send(doc);
      await assert.rejects(feed.file('sim'), /blob.*missing/);
      const blob = artifactDoc('2', [
        {
          id: 'g:blob:2:0',
          schema: 1,
          type: 'blob_registered',
          data: { kind: 'file', sha256: digest, bytes: 1, asset: 'one' },
        },
      ]);
      await send(doc, blob);
      const pending = feed.file('sim');
      await send(
        doc,
        blob,
        artifactDoc('3', [artifactRecord(1, 'state_changed', { activities: [] }, 'h')], 'h'),
      );
      assert.equal((feed as any).blobs.files.size, 0);
      resolveFetch(new Response(Buffer.from(bytes).toString('base64')));
      await assert.rejects(pending, /cancel|abort/i);
      await assert.rejects(feed.file('sim'), /post.*missing/);
    });
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('local stream failure refreshes after five seconds and stops polling when opened', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  const oldClock = (globalThis as any).__liveClock;
  let now = 0,
    nextTimer = 0,
    polls = 0;
  const timers = new Map<number, { at: number; callback: () => void | Promise<void> }>();
  const streams: any[] = [];
  const clock = {
    setTimeout(callback: () => void | Promise<void>, ms: number) {
      const id = ++nextTimer;
      timers.set(id, { at: now + ms, callback });
      return id;
    },
    clearTimeout(id: number) {
      timers.delete(id);
    },
    async advance(ms: number) {
      const end = now + ms;
      while (true) {
        const due = [...timers].find(([, timer]) => timer.at <= end);
        if (!due) break;
        const [id, timer] = due;
        now = timer.at;
        timers.delete(id);
        await timer.callback();
      }
      now = end;
    },
  };
  try {
    (globalThis as any).__liveClock = clock;
    globalThis.fetch = async () => json({ progress_id: ++polls, activities: [], events: [] });
    (globalThis as any).EventSource = class {
      static OPEN = 1;
      readyState = 0;
      onopen?: () => void;
      onerror?: () => void;
      url: string;
      constructor(url: string) {
        this.url = url;
        streams.push(this);
      }
      addEventListener() {}
      open() {
        this.readyState = 1;
        this.onopen?.();
      }
      fail() {
        this.onerror?.();
      }
      close() {
        this.readyState = 2;
      }
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    try {
      streams[0].fail();
      await clock.advance(4999);
      assert.equal(polls, 1);
      await clock.advance(1);
      assert.equal(polls, 2);
      assert.equal(streams.length, 2);
      assert.equal(streams.at(-1).url, 'https://example.test/events?after=2');
      streams.at(-1).open();
      await clock.advance(15000);
      assert.equal(polls, 2);
      assert.equal(streams.length, 2);
      assert.equal(feed.status.kind, 'live');
      streams.at(-1).fail();
      streams.at(-1).open();
      await clock.advance(5000);
      assert.equal(polls, 2, 'opening the stream cancels the pending fallback poll');
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
    (globalThis as any).__liveClock = oldClock;
  }
});

test('part_shown keeps the latest of each part until its run finishes, and its blob is checked', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  const bytes = new Uint8Array([1, 2, 3]);
  const urls: string[] = [];
  try {
    globalThis.fetch = (async (url: string) => {
      urls.push(String(url));
      if (String(url).includes('/files/')) return new Response(bytes);
      return json({ activities: [], progress_id: 0 });
    }) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    const activity = {
      id: 0,
      tool: 'build',
      started: 1,
      finished: null,
      arguments: {},
      error: false,
    };
    const shown = (id: number, blob: string) =>
      record(id, 'part_shown', {
        activity: 0,
        target: 'frame',
        part: 'frame.web',
        index: id,
        blob,
        bytes: 3,
      });
    send(record(1, 'activity_started', { activity }));
    send(shown(2, 'a'.repeat(64)));
    send(shown(3, sha(bytes)));
    assert.equal(feed.state.progress_id, 3);
    assert.deepEqual(
      (feed.state as any).parts_shown.map((item: any) => item.blob),
      [sha(bytes)],
    );
    assert.deepEqual(await (feed as any).partBlob(sha(bytes)), bytes);
    assert.ok(urls.at(-1)?.endsWith(`/files/${sha(bytes)}`));
    await assert.rejects((feed as any).partBlob('b'.repeat(64)), /SHA-256 does not match/);
    send(record(4, 'activity_finished', { activity: { ...activity, finished: 2 } }));
    assert.deepEqual((feed.state as any).parts_shown, []);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('query keeps the latest query of each run until its run finishes', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  try {
    globalThis.fetch = (async () => json({ activities: [], progress_id: 0 })) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    const changes: string[] = [];
    feed.subscribe((_source: unknown, change: any) => changes.push(change.type));
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    const activity = {
      id: 0,
      tool: 'build',
      started: 1,
      finished: null,
      arguments: {},
      error: false,
    };
    const query = (id: number, faces: string[]) =>
      record(id, 'query', {
        activity: 0,
        target: 'frame',
        part: 'frame.web',
        faces,
        call: 'FaceList.highest',
        line: 'model.py:12',
        index: id,
      });
    send(record(1, 'activity_started', { activity }));
    send(query(2, ['Face(1v1)']));
    send(query(3, []));
    assert.deepEqual(
      (feed.state as any).queries.map((item: any) => item.index),
      [3],
    );
    assert.equal(changes.filter((type) => type === 'query').length, 2);
    send(record(4, 'activity_finished', { activity: { ...activity, finished: 2 } }));
    assert.deepEqual((feed.state as any).queries, []);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('records from before the page opened are marked replay; later ones are not', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  let notify: any;
  const activity = {
    id: 0,
    tool: 'render',
    started: 1,
    finished: null,
    arguments: {},
    error: false,
  };
  const doc = (id: string, order: string, items: object[]) => ({
    id,
    data: () => ({
      generation: 'run',
      order,
      records: items.map((r: any) => ({
        ...r,
        id: `run:p:${r.id}`,
        data: { ...r.data, progress_id: r.id },
      })),
    }),
  });
  const first = doc('send-1', '001', [
    record(1, 'content_posted', { name: 'note', value: 1 }),
    record(2, 'activity_started', { activity }),
    record(3, 'activity_finished', { activity: { ...activity, finished: 2 } }),
  ]);
  const second = doc('send-2', '002', [
    record(4, 'activity_started', { activity: { ...activity, id: 1 } }),
  ]);
  try {
    globalThis.fetch = (async () => new Response('', { status: 404 })) as any;
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({
            onSnapshot: (fn: any) => {
              notify = fn;
              return () => {};
            },
          }),
        }),
      }),
    };
    const feed = await openFeed({ host: 'artifact', base: 'https://example.test/viewer/' });
    const changes: Array<[string, boolean]> = [];
    feed.subscribe((_source: unknown, change: any) =>
      changes.push([change.type, change.replay === true]),
    );
    notify({ docs: [first] });
    await wait(() => feed.state.progress_id === 3);
    await wait(() => changes.some(([type]) => type === 'status'));
    const records = changes.filter(
      ([type]) => type.startsWith('activity_') || type === 'content_posted',
    );
    assert.deepEqual(records, [
      ['content_posted', true],
      ['activity_started', true],
      ['activity_finished', true],
    ]);
    assert.deepEqual(changes.at(-1), ['status', false], 'the feed says when it has caught up');
    changes.length = 0;
    notify({ docs: [first, second] });
    await wait(() => feed.state.progress_id === 4);
    assert.deepEqual(
      changes.filter(([type]) => type === 'activity_started'),
      [['activity_started', false]],
      'a document sent while the page is open is news',
    );
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('a Site page replays the records since the snapshot, then plays new ones', async () => {
  const oldFetch = globalThis.fetch;
  let next = false;
  const event = (cursor: number, r: any) => ({ ...r, id: `run:p:${r.id}`, cursor });
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json')) return new Response('', { status: 404 });
      if (url.includes('/api/events?from=latest_snapshot'))
        return json({
          events: [event(1, record(1, 'activity_started', { activity: item }))],
          has_more: false,
        });
      if (url.includes('/api/events?after=1'))
        return json({
          events: next
            ? [event(2, record(2, 'activity_updated', { activity: { ...item, about: 'Later' } }))]
            : [],
          has_more: false,
        });
      throw Error(`unexpected URL ${url}`);
    };
    const changes: Array<[string, boolean]> = [];
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    feed.subscribe((_source: unknown, change: any) =>
      changes.push([change.type, change.replay === true]),
    );
    // The first poll ran before this listener; a reset reads from the snapshot again.
    (feed as any).siteReset();
    await (feed as any).sitePoll();
    assert.deepEqual(
      changes.filter(([type]) => type === 'activity_started'),
      [['activity_started', true]],
    );
    next = true;
    await (feed as any).sitePoll();
    assert.deepEqual(
      changes.filter(([type]) => type === 'activity_updated'),
      [['activity_updated', false]],
    );
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('a part_shown record that replaces another drops the one it replaces', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  try {
    globalThis.fetch = (async () => json({ activities: [], progress_id: 0 })) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    const shown = (id: number, part: string, extra = {}) =>
      record(id, 'part_shown', {
        activity: 0,
        target: 'frame',
        part,
        index: id,
        blob: 'a'.repeat(64),
        bytes: 3,
        ...extra,
      });
    send(shown(1, 'side.bolt'));
    send(shown(2, 'side.nut'));
    send(shown(3, 'frame.side.bolt', { replaces: 'side.bolt', location: Array(16).fill(0) }));
    assert.deepEqual(
      (feed.state as any).parts_shown.map((item: any) => item.part),
      ['side.nut', 'frame.side.bolt'],
    );
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('a local page opened during a build gets the parts it showed so far', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  const part = {
    activity: 0,
    target: 'frame',
    part: 'frame.web',
    index: 0,
    blob: 'a'.repeat(64),
    bytes: 3,
  };
  try {
    const parts = [part, { part: 'no target' }];
    globalThis.fetch = (async () =>
      json({ activities: [], progress_id: 2, parts_shown: parts })) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    assert.deepEqual((feed.state as any).parts_shown, [part], 'invalid records are left out');
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    send(record(3, 'part_shown', { ...part, index: 1 }));
    assert.deepEqual(
      (feed.state as any).parts_shown.map((item: any) => item.index),
      [1],
      'a later record for the part replaces the one the page opened with',
    );
    // A checkpoint without parts keeps them.
    send(record(4, 'state_changed', { activities: [] }));
    assert.equal((feed.state as any).parts_shown.length, 1);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('a local page opened after a build gets part_diffs and part_diffs_done with key and cut rules', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  const fp = 'f'.repeat(64);
  const oldA = '1'.repeat(64);
  const newA = '2'.repeat(64);
  const newB = '3'.repeat(64);
  const blobA = 'b'.repeat(64);
  const partFile = 'c'.repeat(64);
  const diffChanged = {
    activity: 4,
    target: 'frame',
    fingerprint: fp,
    change: 'changed',
    old: oldA,
    new: newA,
    uses: [[0, 0]],
    blob: blobA,
    files: [
      [blobA, 12],
      [partFile, 34],
    ],
    name: 'frame.web',
  };
  const doneFrame = { activity: 4, target: 'frame', fingerprint: fp, cut: false };
  const cutDone = { activity: 4, target: 'other', fingerprint: fp, cut: true };
  try {
    const initialDiffs = [
      diffChanged,
      { activity: -1, target: 'frame', fingerprint: fp, change: 'new', new: newB, uses: [[0, 0]] },
      { activity: 4, target: 'frame', fingerprint: fp, change: 'same', old: oldA, new: oldA },
      { activity: 4, target: 'frame', fingerprint: fp, change: 'new', old: oldA, new: newB },
      { activity: 4, target: 'frame', fingerprint: fp, change: 'changed', blob: blobA },
      { target: 'frame', part: 'frame.rail' },
    ];
    globalThis.fetch = (async () =>
      json({
        activities: [],
        progress_id: 9,
        part_diffs: initialDiffs,
        part_diffs_done: [
          doneFrame,
          cutDone,
          { activity: -1, target: 'frame', fingerprint: fp, cut: false },
          { target: 'bad' },
        ],
      })) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    assert.deepEqual(
      (feed.state as any).part_diffs,
      [diffChanged],
      'invalid part_diff records are left out',
    );
    assert.deepEqual(
      (feed.state as any).part_diffs_done,
      [doneFrame],
      'cut and invalid part_diff_done records are left out',
    );

    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    // Another change in the same run with a distinct (target, change, old, new) key is added.
    const diffNew = {
      activity: 4,
      target: 'frame',
      fingerprint: fp,
      change: 'new',
      new: newB,
      uses: [[1, 0]],
    };
    send(record(10, 'part_diff', diffNew));
    assert.deepEqual(
      (feed.state as any).part_diffs.map((item: any) => item.change),
      ['changed', 'new'],
    );
    // Same (target, change, old, new) key in the same run replaces the earlier record.
    send(
      record(11, 'part_diff', {
        ...diffChanged,
        uses: [
          [0, 0],
          [0, 1],
        ],
      }),
    );
    assert.equal((feed.state as any).part_diffs.length, 2);
    assert.deepEqual((feed.state as any).part_diffs.at(-1).uses, [
      [0, 0],
      [0, 1],
    ]);
    // Target-level failed record without uses is accepted.
    const targetFailed = {
      activity: 4,
      target: 'bracket',
      fingerprint: fp,
      change: 'failed',
      reason: 'load timed out',
    };
    send(record(12, 'part_diff', targetFailed));
    assert.ok((feed.state as any).part_diffs.some((item: any) => item.target === 'bracket'));

    // A later run replaces earlier runs' part_diffs and part_diffs_done for that target.
    send(
      record(13, 'part_diff', {
        activity: 7,
        target: 'frame',
        fingerprint: fp,
        change: 'moved',
        old: oldA,
        new: oldA,
        uses: [[0, 0]],
        placements: [[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]],
      }),
    );
    assert.deepEqual(
      (feed.state as any).part_diffs
        .filter((item: any) => item.target === 'frame')
        .map((item: any) => [item.activity, item.change]),
      [[7, 'moved']],
    );
    assert.deepEqual(
      (feed.state as any).part_diffs_done.filter((item: any) => item.target === 'frame'),
      [],
      'newer run cleared prior done state',
    );
    // A late cut done event from an older run is not kept as done state.
    send(
      record(14, 'part_diff_done', { activity: 4, target: 'frame', fingerprint: fp, cut: true }),
    );
    assert.deepEqual(
      (feed.state as any).part_diffs_done.filter((item: any) => item.target === 'frame'),
      [],
    );
    // Non-cut done for run 7 is kept; a checkpoint without part_diffs keeps them.
    send(
      record(15, 'part_diff_done', { activity: 7, target: 'frame', fingerprint: fp, cut: false }),
    );
    assert.equal((feed.state as any).part_diffs_done.length, 1);
    send(record(16, 'state_changed', { activities: [] }));
    assert.equal((feed.state as any).part_diffs.length, 2);
    assert.equal((feed.state as any).part_diffs_done.length, 1);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('pre-PR-3 feed reader with old isPartChange skips new part_diff records and keeps applying later events', async () => {
  const { readFileSync } = await import('node:fs');
  const { moduleUrl } = await import('./module-url.ts');
  const source = readFileSync(new URL('../../examples/golf-feed.js', import.meta.url), 'utf8');
  // Patch the current feed source back to the pre-PR-3 `part_change`-only switch branch.
  const oldReaderSource = source
    .replaceAll('import.meta.url', "'https://example.test/golf-feed.js'")
    .replace(
      /case 'part_diff': \{[\s\S]*?case 'model_state': \{/,
      `case 'part_change': {
      if (typeof data?.target !== 'string' || typeof data.part !== 'string' || typeof data.change !== 'string' || !Number.isSafeInteger(data.activity)) return false;
      state.part_changes = (state.part_changes ?? []).filter((item) => item.target !== data.target || (item.activity === data.activity && item.part !== data.part));
      state.part_changes.push(data);
      break;
    }
    case 'model_state': {`,
    );
  assert.notEqual(oldReaderSource, source, 'old reader patch applied');
  const oldFeedMod = await import(moduleUrl(oldReaderSource, 'golf-feed-old-reader.js'));

  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  let stateFetches = 0;
  const fp = 'f'.repeat(64);
  try {
    globalThis.fetch = (async () => {
      stateFetches += 1;
      return json({ activities: [], progress_id: 0 });
    }) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await oldFeedMod.openFeed({ host: 'local', base: 'https://example.test/' });
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    send(
      record(1, 'part_diff', {
        activity: 0,
        target: 'stand',
        fingerprint: fp,
        change: 'new',
        new: 'a'.repeat(64),
        uses: [[0, 0]],
      }),
    );
    send(
      record(2, 'part_diff_done', { activity: 0, target: 'stand', fingerprint: fp, cut: false }),
    );
    send(record(3, 'content_posted', { name: 'summary', value: { ok: true } }));
    assert.equal(stateFetches, 1, 'old reader did not recover/reset on new record types');
    assert.equal(feed.state.progress_id, 3, 'progress advanced past new records');
    assert.deepEqual(
      feed.state.posts.get('summary'),
      { value: { ok: true } },
      'events after part_diff and part_diff_done still apply',
    );
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('a Site page opened during a build gets the parts its checkpoint gives', async () => {
  const oldFetch = globalThis.fetch;
  const part = {
    activity: 0,
    target: 'frame',
    part: 'frame.web',
    index: 0,
    blob: 'a'.repeat(64),
    bytes: 3,
  };
  const later = { ...part, part: 'frame.flange', index: 1, blob: 'b'.repeat(64) };
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json')) return new Response('', { status: 404 });
      if (url.endsWith('/api/events?from=latest_snapshot&page=1&pose=1'))
        return json({
          events: [
            {
              ...record(1, 'state_changed', {
                activities: [],
                progress_id: 2,
                parts_shown: [part, { part: 'no target' }],
              }),
              id: 'run:seed:2:0',
              cursor: 1,
            },
            {
              ...record(3, 'part_shown', { ...later, progress_id: 3 }),
              id: 'run:p:3',
              cursor: 2,
            },
          ],
          has_more: false,
        });
      if (url.includes('/api/events?after=2')) return json({ events: [], has_more: false });
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    await wait(() => (feed.state as any).parts_shown?.length === 2);
    assert.deepEqual(
      (feed.state as any).parts_shown.map((item: any) => item.part),
      ['frame.web', 'frame.flange'],
      'the checkpoint parts, without invalid ones, then those recorded after it',
    );
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('a saved Site snapshot is history: its change is marked replay', async () => {
  const oldFetch = globalThis.fetch;
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/state.json')) return json({ activities: [], progress_id: 5 });
      if (url.includes('/api/events')) return json({ events: [], has_more: false });
      throw Error(`unexpected URL ${url}`);
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    const changes: Array<[string, boolean]> = [];
    feed.subscribe((_source: unknown, change: any) =>
      changes.push([change.type, change.replay === true]),
    );
    (feed as any).state = { ...feed.state, generation: 'other' };
    await (feed as any).siteSnapshot();
    assert.deepEqual(changes, [
      ['snapshot', true],
      ['status', false],
    ]);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test('model_state keeps the latest state of each model that is not current', async () => {
  const oldFetch = globalThis.fetch;
  const oldEventSource = (globalThis as any).EventSource;
  let stream: any;
  const edited = { model: 'plate', state: 'editing', fingerprint: 'b', files: ['src/plate.py'] };
  try {
    globalThis.fetch = (async () =>
      json({
        activities: [item],
        progress_id: 2,
        model_states: [edited, { model: 'frame', state: 'current' }, { state: 'editing' }],
      })) as any;
    (globalThis as any).EventSource = class {
      listeners = new Map();
      constructor() {
        stream = this;
      }
      addEventListener(name: string, fn: (event: any) => void) {
        this.listeners.set(name, fn);
      }
      close() {}
    };
    const feed = await openFeed({ host: 'local', base: 'https://example.test/' });
    assert.deepEqual((feed.state as any).model_states, [edited], 'a page opened later gets it');
    const send = (r: object) => stream.listeners.get('progress')({ data: JSON.stringify(r) });
    const stale = { model: 'plate', state: 'out_of_date', fingerprint: 'b', reason: 'x' };
    send(record(3, 'model_state', stale));
    send(record(4, 'model_state', { model: 'frame', state: 'maybe_out_of_date' }));
    assert.deepEqual(
      (feed.state as any).model_states.map((item: any) => [item.model, item.state]),
      [
        ['plate', 'out_of_date'],
        ['frame', 'maybe_out_of_date'],
      ],
    );
    // A checkpoint without states keeps them; a current record drops the model.
    send(record(5, 'state_changed', { activities: [item] }));
    send(record(6, 'model_state', { model: 'frame', state: 'current', fingerprint: null }));
    assert.deepEqual((feed.state as any).model_states, [stale]);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).EventSource = oldEventSource;
  }
});

test('artifact packed fixture fetches its pack once and caches every member across models', async () => {
  const { readFileSync } = await import('node:fs');
  const fixture = JSON.parse(
    readFileSync(new URL('../fixtures/packed-stage-fixture.json', import.meta.url), 'utf8'),
  ) as {
    blobs: Record<string, string>;
    document: { generation: string; order: string; records: any[] };
  };
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  let notify: any;
  const blobUrls: string[] = [];
  try {
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({
            onSnapshot: (fn: any) => {
              notify = fn;
              return () => {};
            },
          }),
        }),
      }),
    };
    globalThis.fetch = async (input) => {
      const url = String(input);
      blobUrls.push(url);
      const id = url.split('/_blob/')[1];
      const body = fixture.blobs[id];
      if (!body) return new Response('missing', { status: 404 });
      return new Response(body);
    };
    const feed = await openFeed({ host: 'artifact' });
    await wait(() => Boolean(notify));
    notify({ docs: [{ id: 'checkpoint', data: () => fixture.document }] });
    await wait(() => Boolean((feed.state as any).catalog));
    const catalog = (feed.state as any).catalog;
    const asmPath = catalog.models.assembly.geometry;
    const partPath = catalog.models.part.geometry;
    const asmIndex = await feed.projectGeometry(asmPath);
    const partIndex = await feed.projectGeometry(partPath);
    assert.ok(asmIndex.length > 0 && partIndex.length > 0);
    // Fetch every member registered in blobs.files through partBlob too.
    for (const shaKey of (feed as any).blobs.files.keys()) {
      const bytes = await (feed as any).partBlob(shaKey);
      assert.equal(sha(bytes), shaKey);
    }
    assert.deepEqual(blobUrls, ['/_blob/fx0000'], 'one pack fetch serves both indexes and parts');
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('shared pack fetch coalesces callers, aborts only when all cancel, and removes failed fetches', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  const partA = new Uint8Array([1, 2, 3, 4]);
  const partB = new Uint8Array([5, 6, 7, 8, 9]);
  const packBytes = new Uint8Array([...partA, ...partB]);
  const shaA = sha(partA);
  const shaB = sha(partB);
  const packSha = sha(packBytes);
  const packRecord = {
    kind: 'pack',
    asset: 'pack-1',
    encoding: 'base64',
    bytes: packBytes.length,
    sha256: packSha,
    members: [
      [shaA, 0, partA.length],
      [shaB, partA.length, partB.length],
    ],
  };
  try {
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({ orderBy: () => ({ onSnapshot: () => () => {} }) }),
      }),
    };
    const feed = await openFeed({ host: 'artifact' });
    (feed as any).register(packRecord);

    // 1. Two callers share one fetch: aborting caller 1 keeps the fetch alive for caller 2.
    let fetchCount = 0;
    let packSignal: AbortSignal | undefined;
    let releaseFetch!: () => void;
    globalThis.fetch = async (_input, init) => {
      fetchCount += 1;
      packSignal = init?.signal as AbortSignal | undefined;
      await new Promise<void>((resolve, reject) => {
        releaseFetch = resolve;
        packSignal?.addEventListener('abort', () => reject(new Error('aborted')), { once: true });
      });
      return new Response(Buffer.from(packBytes).toString('base64'));
    };
    const c1 = new AbortController();
    const c2 = new AbortController();
    let sharedProgressCalls = 0;
    const sharedProgress = () => {
      sharedProgressCalls += 1;
    };
    const req1 = (feed as any).partBlob(shaA, { signal: c1.signal, progress: sharedProgress });
    const req2 = (feed as any).partBlob(shaB, { signal: c2.signal, progress: sharedProgress });
    assert.equal(fetchCount, 1);
    c1.abort();
    await assert.rejects(req1, /cancelled/);
    assert.equal(packSignal?.aborted, false, 'second caller keeps the shared pack fetch alive');
    releaseFetch();
    assert.deepEqual(await req2, partB);
    assert.equal(
      sharedProgressCalls,
      1,
      'aborting one caller keeps shared progress callback for remaining caller',
    );
    // Both members are now cached: caller 1 retrying shaA needs no fetch.
    assert.deepEqual(await (feed as any).partBlob(shaA), partA);
    assert.equal(fetchCount, 1);

    // 2. When ALL callers abort, the shared pack fetch aborts and is removed so a retry succeeds.
    (feed as any).partCache.clear();
    let secondSignal: AbortSignal | undefined;
    globalThis.fetch = async (_input, init) => {
      fetchCount += 1;
      secondSignal = init?.signal as AbortSignal | undefined;
      if (fetchCount === 2) {
        return await new Promise<Response>((_, reject) => {
          secondSignal?.addEventListener('abort', () => reject(new Error('aborted')), {
            once: true,
          });
        });
      }
      return new Response(Buffer.from(packBytes).toString('base64'));
    };
    const a1 = new AbortController();
    const a2 = new AbortController();
    const r1 = (feed as any).partBlob(shaA, { signal: a1.signal });
    const r2 = (feed as any).partBlob(shaB, { signal: a2.signal });
    a1.abort();
    assert.equal(secondSignal?.aborted, false);
    a2.abort();
    await assert.rejects(r1, /cancelled/);
    await assert.rejects(r2, /cancelled/);
    assert.equal(secondSignal?.aborted, true, 'last caller aborting aborts the shared fetch');
    assert.deepEqual(await (feed as any).partBlob(shaA), partA);
    assert.equal(fetchCount, 3, 'retry starts a fresh fetch');

    // 3. A failed pack fetch is removed so a retry succeeds.
    (feed as any).partCache.clear();
    let failNext = true;
    globalThis.fetch = async () => {
      fetchCount += 1;
      if (failNext) {
        failNext = false;
        return new Response('boom', { status: 500 });
      }
      return new Response(Buffer.from(packBytes).toString('base64'));
    };
    await assert.rejects((feed as any).partBlob(shaA), /HTTP 500/);
    assert.deepEqual(await (feed as any).partBlob(shaA), partA);
    assert.equal(fetchCount, 5);
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('split pack checks pieces and reports progress; part cache survives generation and drops unused SHAs', async () => {
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as any).claude;
  const partKeep = new Uint8Array([10, 11, 12]);
  const partDrop = new Uint8Array([20, 21, 22, 23]);
  const partShown = new Uint8Array([30, 31]);
  const packBytes = new Uint8Array([...partKeep, ...partDrop, ...partShown]);
  const piece0 = packBytes.subarray(0, 4);
  const piece1 = packBytes.subarray(4);
  const shaKeep = sha(partKeep);
  const shaDrop = sha(partDrop);
  const shaShown = sha(partShown);
  const pieceBlobs: Record<string, Uint8Array> = { p0: piece0, p1: piece1 };
  let fetches = 0;
  try {
    (globalThis as any).claude = {
      use: async () => ({
        collection: () => ({ orderBy: () => ({ onSnapshot: () => () => {} }) }),
      }),
    };
    globalThis.fetch = async (input) => {
      fetches += 1;
      const id = String(input).split('/_blob/')[1];
      return new Response(Buffer.from(pieceBlobs[id]).toString('base64'));
    };
    const feed = await openFeed({ host: 'artifact' });
    (feed as any).register({
      kind: 'pack',
      assets: ['p0', 'p1'],
      pieces: [
        { bytes: piece0.length, sha256: sha(piece0) },
        { bytes: piece1.length, sha256: sha(piece1) },
      ],
      encoding: 'base64',
      bytes: packBytes.length,
      sha256: sha(packBytes),
      members: [
        [shaKeep, 0, partKeep.length],
        [shaDrop, partKeep.length, partDrop.length],
        [shaShown, partKeep.length + partDrop.length, partShown.length],
      ],
    });
    let progressCount = 0;
    assert.deepEqual(
      await (feed as any).partBlob(shaKeep, {
        progress: () => {
          progressCount += 1;
        },
      }),
      partKeep,
    );
    assert.equal(progressCount, 2, 'progress fires once per piece');
    assert.equal(fetches, 2);

    // New generation keeps cached parts across resetGeneration until prunePartCache runs.
    (feed as any).resetGeneration('gen-2');
    assert.equal((feed as any).blobs.files.size, 0);
    assert.equal((feed as any).partCache.size, 3);
    assert.deepEqual(await (feed as any).partBlob(shaKeep), partKeep);
    assert.equal(fetches, 2, 'cached part reused across generation without fetching');

    // Generation 2 keeps shaKeep via blobs.files and shaShown via shown-model retention, dropping shaDrop.
    (feed as any).register({
      kind: 'pack',
      asset: 'pack-g2',
      encoding: 'base64',
      bytes: partKeep.length,
      sha256: shaKeep,
      members: [[shaKeep, 0, partKeep.length]],
    });
    (feed as any).prunePartCache([shaShown]);
    assert.equal((feed as any).partCache.has(shaKeep), true);
    assert.equal((feed as any).partCache.has(shaShown), true);
    assert.equal((feed as any).partCache.has(shaDrop), false, 'unused SHA is dropped');

    // Every file named by a part_diff record stays cached while its record is kept,
    // and is dropped once a newer record or checkpoint replaces it.
    (feed as any).partCache.set(shaDrop, partDrop);
    (feed as any).state.part_diffs = [
      {
        activity: 1,
        target: 'frame',
        fingerprint: 'f'.repeat(64),
        change: 'changed',
        old: '1'.repeat(64),
        new: '2'.repeat(64),
        blob: shaShown,
        files: [
          [shaShown, partShown.length],
          [shaDrop, partDrop.length],
        ],
      },
    ];
    (feed as any).prunePartCache([]);
    assert.equal((feed as any).partCache.has(shaShown), true, 'part diff index file is kept');
    assert.equal((feed as any).partCache.has(shaDrop), true, 'part diff referenced part is kept');
    const replacement = new Uint8Array([40, 41, 42]);
    const shaReplacement = sha(replacement);
    (feed as any).partCache.set(shaReplacement, replacement);
    (feed as any).apply({
      schema: 1,
      type: 'part_diff',
      data: {
        activity: 2,
        target: 'frame',
        fingerprint: 'f'.repeat(64),
        change: 'removed',
        old: '3'.repeat(64),
        placements: [[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]],
        blob: shaReplacement,
        files: [[shaReplacement, replacement.length]],
      },
    });
    (feed as any).prunePartCache([]);
    assert.equal((feed as any).partCache.has(shaReplacement), true, 'replacement diff blob kept');
    assert.equal((feed as any).partCache.has(shaShown), false, 'replaced diff blob is dropped');
    assert.equal((feed as any).partCache.has(shaDrop), false, 'replaced diff file is dropped');
    feed.close();
  } finally {
    globalThis.fetch = oldFetch;
    (globalThis as any).claude = oldClaude;
  }
});

test('artifact overflow part_diff and part_diff_done records after state_changed without progress_id apply', async () => {
  await withArtifact(async (feed, send) => {
    const fp = 'd'.repeat(64);
    const oldSha = '1'.repeat(64);
    const newSha = '2'.repeat(64);
    const blobSha = '3'.repeat(64);
    const partSha = '4'.repeat(64);
    const overflowDoc = artifactDoc('1', [
      artifactRecord(5, 'state_changed', {
        activities: [{ id: 2, tool: 'build', started: 1, finished: 2, error: false }],
        part_diffs: [],
        part_diffs_done: [],
      }),
      {
        id: 'g:part_diff:1:0',
        schema: 1,
        type: 'part_diff',
        data: {
          activity: 2,
          target: 'stand',
          fingerprint: fp,
          change: 'changed',
          old: oldSha,
          new: newSha,
          uses: [[0, 0]],
          blob: blobSha,
          files: [
            [blobSha, 10],
            [partSha, 20],
          ],
          name: 'stand.plate',
        },
      },
      {
        id: 'g:part_diff_done:1:0',
        schema: 1,
        type: 'part_diff_done',
        data: {
          activity: 2,
          target: 'stand',
          fingerprint: fp,
          cut: false,
        },
      },
    ]);
    await send(overflowDoc);
    assert.equal(feed.state.progress_id, 5, 'overflow records do not change progress_id');
    assert.equal(feed.state.part_diffs?.length, 1, 'overflow part_diff applied');
    assert.equal(feed.state.part_diffs?.[0]?.blob, blobSha);
    assert.equal(feed.state.part_diffs_done?.length, 1, 'overflow part_diff_done applied');
    assert.equal(feed.state.part_diffs_done?.[0]?.target, 'stand');
  });
});

test('saved Site serves index and parts from static paths without /api/blobs/', async () => {
  const oldFetch = globalThis.fetch;
  const indexBytes = new Uint8Array([1, 2, 3, 4]);
  const partBytes = new Uint8Array([5, 6, 7]);
  const indexSha = sha(indexBytes);
  const partSha = sha(partBytes);
  const geometry = `/golf/models/${'a'.repeat(64)}.golf-index`;
  const urls: string[] = [];
  try {
    globalThis.fetch = async (input) => {
      const url = String(input);
      urls.push(url);
      if (url.includes('/api/blobs/')) return new Response('unavailable', { status: 404 });
      if (url.includes('/api/events?')) return new Response('unavailable', { status: 503 });
      if (url.endsWith('/state.json')) {
        return json({
          activities: [],
          progress_id: 1,
          catalog: { models: { stand: { fingerprint: 'a'.repeat(64), geometry } }, reports: {} },
          project_files: { [geometry]: indexSha },
        });
      }
      if (url.endsWith(geometry)) return new Response(indexBytes);
      if (url.endsWith(`/files/${partSha}`)) return new Response(partBytes);
      return new Response('missing', { status: 404 });
    };
    const feed = await openFeed({ host: 'site', base: 'https://example.test/' });
    try {
      assert.deepEqual(await feed.projectGeometry(geometry), indexBytes);
      assert.deepEqual(await (feed as any).partBlob(partSha), partBytes);
      assert.ok(!urls.some((u) => u.includes('/api/blobs/')));
      assert.ok(urls.some((u) => u.endsWith(`/files/${partSha}`)));
    } finally {
      feed.close();
    }
  } finally {
    globalThis.fetch = oldFetch;
  }
});
