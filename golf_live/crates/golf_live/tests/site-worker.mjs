// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { registerHooks } from 'node:module';
import { DatabaseSync } from 'node:sqlite';
import test from 'node:test';

const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const env = { GOLF_WRITE_KEY_SHA256: digest('test') };
globalThis.siteTestBindings = env;
registerHooks({
  resolve(specifier, context, next) {
    if (specifier === 'cloudflare:workers') {
      return next('data:text/javascript,export const env = globalThis.siteTestBindings', context);
    }
    if (specifier.endsWith('_golf/auth')) {
      return next(new URL('../src/site/auth.ts', import.meta.url).href, context);
    }
    return next(specifier, context);
  },
});
const events = await import('../src/site/events.ts');
const blobs = await import('../src/site/blobs.ts');
const selection = await import('../src/site/selection.ts');
const runtime = await import('../src/site/runtime.ts');
const presence = await import('../src/site/presence.ts');

function sqliteDb(db) {
  return {
    prepare(sql) {
      const stmt = db.prepare(sql);
      const bound = (...args) => ({
        all: () => ({results: stmt.all(...args)}),
        first: () => stmt.get(...args),
        run: () => stmt.run(...args),
      });
      return {...bound(), bind: bound};
    },
  };
}

function write(path, method, body) {
  return new Request('https://test.site' + path, {
    method, body, headers: {'X-Golf-Write-Key': 'test'},
  });
}

test('event writes validate JSON shape and a fresh reader starts at the latest complete state', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_events (cursor INTEGER PRIMARY KEY, event_id TEXT UNIQUE, schema INTEGER, at INTEGER, type TEXT, payload_json TEXT, payload_sha256 TEXT)');
  db.exec('CREATE TABLE golf_presence (id INTEGER PRIMARY KEY, at INTEGER NOT NULL)');
  env.DB = sqliteDb(db);
  for (const json of ['null', '[]', '1']) {
    assert.equal((await events.POST(write('/api/events', 'POST', json))).status, 400);
  }
  for (const [id, type] of ['state_changed','activity_finished','state_changed','thread_closed'].entries()) {
    const body = JSON.stringify({id: String(id), type, data: {id}});
    assert.equal((await events.POST(write('/api/events','POST',body))).status, 200);
  }
  const read = async query => (await events.GET(new Request('https://test.site/api/events?' + query))).json();
  db.exec('CREATE TABLE golf_pose (id INTEGER PRIMARY KEY, generation TEXT, counter INTEGER, value TEXT)');
  for (const counter of [1,4,2]) {
    const body = JSON.stringify({id:'run', type:'exploration_pose', data:{counter}});
    assert.equal((await events.POST(write('/api/events','POST',body))).status,200);
  }
  const latest = await read('after=4&pose=1');
  assert.deepEqual(latest.events,[]);
  assert.equal(latest.pose.data.counter,4);
  const bootstrap = await read('from=latest_snapshot&limit=1');
  assert.deepEqual(bootstrap.events.map(e => e.id), ['2']);
  assert.equal(bootstrap.has_more, true);
  assert.deepEqual((await read('after=' + bootstrap.cursor)).events.map(e => e.id), ['3']);
  db.close();
});

test('a marked page poll of events is seen by golf live and other reads are not', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_events (cursor INTEGER PRIMARY KEY, event_id TEXT UNIQUE, schema INTEGER, at INTEGER, type TEXT, payload_json TEXT, payload_sha256 TEXT)');
  db.exec('CREATE TABLE golf_presence (id INTEGER PRIMARY KEY, at INTEGER NOT NULL)');
  env.DB = sqliteDb(db);
  const seen = async () => (await presence.GET(write('/api/presence', 'GET'))).json();
  const read = path => events.GET(new Request('https://test.site' + path));
  const unseen = await seen();
  assert.equal(unseen.page_seen_at, null);
  assert.ok(Math.abs(unseen.at - Date.now()) < 5000, 'the Worker reports its own clock');
  assert.equal((await events.GET(write('/api/events?after=0', 'GET'))).status, 200);
  assert.equal((await read('/api/events?after=0')).status, 200);
  assert.equal((await seen()).page_seen_at, null, 'a read without the page marker is not a page');
  const before = Date.now();
  assert.equal((await read('/api/events?after=0&page=1')).status, 200);
  const after = await seen();
  assert.ok(after.page_seen_at >= before && after.page_seen_at <= after.at, 'the page poll is recorded');
  assert.equal((await presence.GET(new Request('https://test.site/api/presence'))).status, 401);
  db.close();
});

test('page polls write when a page was seen at most once a second', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_events (cursor INTEGER PRIMARY KEY, event_id TEXT UNIQUE, schema INTEGER, at INTEGER, type TEXT, payload_json TEXT, payload_sha256 TEXT)');
  db.exec('CREATE TABLE golf_presence (id INTEGER PRIMARY KEY, at INTEGER NOT NULL)');
  env.DB = sqliteDb(db);
  const stored = () => db.prepare('SELECT at FROM golf_presence WHERE id = 1').get()?.at;
  const poll = () => events.GET(new Request('https://test.site/api/events?after=0&page=1'));
  const realNow = Date.now;
  try {
    let now = 1_000_000;
    Date.now = () => now;
    await poll();
    assert.equal(stored(), 1_000_000, 'the first poll inserts the row');
    now += 400;
    await poll();
    now += 400;
    await poll();
    assert.equal(stored(), 1_000_000, 'polls within a second of the stored time write nothing');
    now += 300;
    await poll();
    assert.equal(stored(), 1_001_100, 'a poll more than a second later writes its time');
    assert.equal(db.prepare('SELECT count(*) AS n FROM golf_presence').get().n, 1);
  } finally {
    Date.now = realNow;
  }
  db.close();
});

test('a failed presence write does not stop a page reading its events', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_events (cursor INTEGER PRIMARY KEY, event_id TEXT UNIQUE, schema INTEGER, at INTEGER, type TEXT, payload_json TEXT, payload_sha256 TEXT)');
  // No golf_presence table: the write fails.
  env.DB = sqliteDb(db);
  assert.equal((await events.POST(write('/api/events', 'POST', JSON.stringify({id: 'a', type: 'activity_started', data: {}})))).status, 200);
  const realError = console.error;
  const logged = [];
  console.error = (...args) => logged.push(args);
  try {
    const response = await events.GET(new Request('https://test.site/api/events?after=0&page=1'));
    assert.equal(response.status, 200);
    assert.deepEqual((await response.json()).events.map(event => event.id), ['a']);
  } finally {
    console.error = realError;
  }
  assert.equal(logged.length, 1, 'the failure is logged');
  db.close();
});

test('post then get returns the value, including a clear', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_selection (id INTEGER PRIMARY KEY, value TEXT, at INTEGER NOT NULL)');
  env.DB = {
    prepare(sql) {
      const stmt = db.prepare(sql);
      return {
        bind(...args) {
          return {run: () => stmt.run(...args), first: () => stmt.get(...args)};
        },
        first: () => stmt.get(),
      };
    },
  };
  const post = body => selection.POST(new Request('https://test.site/api/selection', {
    method: 'POST', body, headers: {Origin: 'https://test.site', 'Sec-Fetch-Site': 'same-origin'},
  }));
  const get = () => selection.GET(write('/api/selection', 'GET'));
  const value = {format: 6, generation: 'abc', version: null, at: Date.now() + 300_000,
    groups: [], tree: {selected: {report: 'analysis', overlay: 'result', fingerprint: 'abc', model: 'overlay'},
      hidden: [{artifact: 'bracket', fingerprint: 'abc', model: 'bracket', occurrence: '/0', part: 'base'}]},
    revisions: null, sections: [], omitted: 0, unsupported: 0};
  const before = Date.now();
  assert.equal((await post(JSON.stringify(value))).status, 200);
  const received = await (await get()).json();
  assert.deepEqual(received.golf_selection, value);
  assert.equal((await post(JSON.stringify({...value, tree: {selected: {
    artifact: 'bracket', fingerprint: 'abc', model: 'bracket', group: 'transfer:frame'
  }, hidden: []}}))).status, 400, 'transfer-group keys are not tree targets');
  assert.ok(received.at >= before && received.at <= Date.now(), 'value ordered by Worker receipt');
  const grouped = {...value, groups: [{colour: 'orange', references: [], entities: [{
    artifact: 'stand', fingerprint: 'a'.repeat(64), occurrence: '/plate', part: 'plate',
    ids: Array.from({length: 40}, (_, i) => ({id: `Face(${i}v1)`})),
  }]}]};
  assert.equal((await post(JSON.stringify(grouped))).status, 200, 'grouped faces accepted');
  assert.deepEqual((await (await get()).json()).golf_selection, grouped);
  assert.equal((await post(JSON.stringify({...grouped, groups: [{...grouped.groups[0],
    entities: [{...grouped.groups[0].entities[0], ids: [{id: 'Face(1v1)', fingerprint: 'bad'}]}]}]}))).status, 400,
  'face identity cannot be repeated inside an id');
  assert.equal((await post(JSON.stringify({...grouped, groups: [{...grouped.groups[0],
    entities: [{...grouped.groups[0].entities[0], ids: Array.from({length: 4097}, (_, i) => ({id: `Face(${i}v1)`}))}]}]}))).status, 400,
  'face count, not face-set count, enforces the entry limit');
  const attached = {...value, groups: [{colour: 'orange', entities: [], references: [
    {kind: 'point', name: 'datum', at: [0, 0, 0],
      on: {part: 'plate', id: 'Face(1v1)', instance: '/plate'}},
  ]}]};
  assert.equal((await post(JSON.stringify(attached))).status, 200);
  for (const key of ['part', 'id', 'instance']) {
    for (const invalid of ['', 42, null]) {
      const broken = structuredClone(attached);
      broken.groups[0].references[0].on[key] = invalid;
      assert.equal((await post(JSON.stringify(broken))).status, 400, `${key} must be non-empty text`);
    }
    const broken = structuredClone(attached);
    delete broken.groups[0].references[0].on[key];
    assert.equal((await post(JSON.stringify(broken))).status, 400, `missing ${key} refused`);
  }
  const {artifact: _artifact, ...missingArtifact} = grouped.groups[0].entities[0];
  assert.equal((await post(JSON.stringify({...grouped, groups: [{...grouped.groups[0],
    entities: [missingArtifact]}]}))).status, 400, 'partial identity refused');
  assert.equal((await post('null')).status, 200);
  const cleared = await (await get()).json();
  assert.equal(cleared.golf_selection, null);
  assert.ok(cleared.at >= received.at && cleared.at <= Date.now(), 'clear ordered by Worker receipt');
  assert.equal((await selection.POST(new Request('https://test.site/api/selection', {
    method: 'POST', body: JSON.stringify(value),
    headers: {Origin: 'https://other.site', 'Sec-Fetch-Site': 'same-origin'},
  }))).status, 403);
  assert.equal((await selection.GET(new Request('https://test.site/api/selection'))).status, 401);
  assert.equal((await selection.POST(new Request('https://test.site/api/selection', {
    method: 'POST', body: JSON.stringify(value),
    headers: {Origin: 'https://test.site', 'Sec-Fetch-Site': 'cross-site'},
  }))).status, 403);
  for (const format of [1, 2, 3, 4, 5, 7]) {
    const old = await post(JSON.stringify({format}));
    assert.equal(old.status, 400);
    assert.deepEqual(await old.json(), {error: 'golf selection requires format 6; reload the page to replace an older selection'});
  }
  const revision = {report: 'history', from: 'before', to: 'after', fraction: 0.5};
  const hidden = Array.from({length: 4095}, (_, i) => ({artifact: 'bracket',
    fingerprint: 'abc', model: 'bracket', occurrence: `/${i}`}));
  assert.equal((await post(JSON.stringify({...value, revisions: revision,
    tree: {selected: null, hidden}}))).status, 200, '4095 hides and a revision fit');
  hidden.push({artifact: 'bracket', fingerprint: 'abc', model: 'bracket', occurrence: '/4095'});
  assert.equal((await post(JSON.stringify({...value, revisions: revision,
    tree: {selected: null, hidden}}))).status, 400, 'a revision counts as an entry');
  assert.equal((await post(JSON.stringify({...value, tree: {selected: {artifact: 'bracket', report: 'analysis',
    fingerprint: 'abc', model: 'bracket'}, hidden: []}}))).status, 400);
  db.prepare('UPDATE golf_selection SET value = ? WHERE id = 1').run('{"format":4}');
  const obsolete = await get();
  assert.equal(obsolete.status, 409, 'stored old format needs a reload');
  assert.deepEqual(await obsolete.json(), {error: 'golf selection requires format 6; reload the page to replace an older selection'});
  assert.equal((await (await get()).json()).golf_selection, null, 'obsolete selection cleared');
  const user = {name: 'user', plane: [0, 0, 1, 2], by: 'user', on: false};
  const agent = {name: 'cut', plane: [1, 0, 0, 3], by: 'agent', on: true};
  const sectionOnly = {...value, groups: [], tree: {selected: null, hidden: []}, sections: [user, agent]};
  assert.equal((await post(JSON.stringify(sectionOnly))).status, 200);
  assert.deepEqual((await (await get()).json()).golf_selection, sectionOnly);
  const invalidSections = [null, {}, [null], [user, user],
    ...['', '__private', 'é'.repeat(33), 7].map(name => [{...agent, name}]),
    ...[[0, 0, 0, 1], [0, 0, 2, 1], [0, 0, 1], [0, 0, 1, 0, 0], [0, 0, '1', 0],
      [0, 0, 1, NaN], [0, 0, 1, Infinity], [1e308, 1e308, 0, 0], [0, 0, 1 + 1e-12, 0]]
      .map(plane => [{...agent, plane}]),
    [{...user, by: 'agent'}], [{...agent, by: 'user'}], [{...agent, by: 'page'}],
    [{...agent, on: false}], [{...user, on: 0}], [{...user, on: 'false'}], [{...user, extra: true}],
  ];
  for (const key of ['name', 'plane', 'by', 'on']) {
    const missing = {...user};
    delete missing[key];
    invalidSections.push([missing]);
  }
  for (const sections of invalidSections) {
    const rejected = await post(JSON.stringify({...sectionOnly, sections}));
    assert.equal(rejected.status, 400, JSON.stringify(sections));
    assert.deepEqual(await rejected.json(), {error: 'selection requires a valid format 6 record or null'});
  }
  assert.deepEqual((await (await get()).json()).golf_selection, sectionOnly, 'invalid writes preserve prior value');
  const {sections: _sections, ...missingSections} = sectionOnly;
  assert.equal((await post(JSON.stringify(missingSections))).status, 400);
  assert.equal((await post(JSON.stringify({...sectionOnly, extra: true}))).status, 400);
  assert.equal((await post(JSON.stringify({...sectionOnly,
    sections: [{...agent, name: 'é'.repeat(32), plane: [0, 0, 1 + 1e-12 / 4, 0]}]}))).status, 200);
  const eight = Array.from({length: 8}, (_, i) => ({...agent, name: `cut-${i}`}));
  const bounded = {...sectionOnly, sections: eight, groups: [{colour: 'orange', references: [], entities: [{
    part: 'plate', ids: Array.from({length: 4088}, (_, i) => ({id: `Face(${i}v1)`})),
  }]}]};
  assert.equal((await post(JSON.stringify(bounded))).status, 200, 'eight sections and 4088 faces fit');
  assert.equal((await post(JSON.stringify({...sectionOnly, sections: [...eight, agent]}))).status, 400, 'ninth section refused');
  bounded.groups[0].entities[0].ids.push({id: 'Face(extra)'});
  assert.equal((await post(JSON.stringify(bounded))).status, 400, 'sections count against shared entry limit');
  db.prepare('UPDATE golf_selection SET value = ? WHERE id = 1').run(JSON.stringify({...sectionOnly, sections: [{...agent, on: false}]}));
  const invalidStored = await get();
  assert.equal(invalidStored.status, 409);
  assert.deepEqual(await invalidStored.json(), {error: 'selection requires a valid format 6 record or null'});
  assert.equal((await (await get()).json()).golf_selection, null, 'invalid sections cleared');
  assert.equal((await post('x'.repeat(1_048_577))).status, 400);
  db.close();
});

test('renderer runtime is stored separately, with origin and error checks', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_runtime (id INTEGER PRIMARY KEY, value TEXT, at INTEGER NOT NULL)');
  env.DB = {
    prepare(sql) {
      const stmt = db.prepare(sql);
      return {
        bind(...args) { return { run: () => stmt.run(...args) }; },
        first: () => stmt.get(),
      };
    },
  };
  const post = (value, origin = 'https://test.site') => runtime.POST(new Request('https://test.site/api/runtime', {
    method: 'POST', body: JSON.stringify(value),
    headers: { Origin: origin, 'Sec-Fetch-Site': 'same-origin' },
  }));
  const get = () => runtime.GET(write('/api/runtime', 'GET'));
  assert.deepEqual(await (await get()).json(), { renderer_stage: null, models: null });
  const value = { action: 'project_display', generation: 'run', page: 'stage', catalog_id: null,
    models: { model: 'a'.repeat(64) }, renderer: { status: 'failed', error: 'WebGL context lost' } };
  assert.equal((await post(value, 'https://other.site')).status, 403);
  assert.equal((await post({ ...value, models: { model: 'bad' } })).status, 400);
  assert.equal((await post({ ...value, renderer: { status: 'ready', error: 'wrong' } })).status, 400);
  assert.equal((await post({ ...value, renderer: { status: 'failed', error: 'x'.repeat(1025) } })).status, 400);
  const before = Date.now();
  assert.equal((await post(value)).status, 200);
  const failed = await (await get()).json();
  assert.equal(failed.renderer_stage.error, 'WebGL context lost');
  assert.deepEqual(failed.models, value.models);
  assert.ok(failed.renderer_stage.at >= before && failed.renderer_stage.at <= Date.now());
  assert.equal((await post({ ...value, renderer: { status: 'ready', error: null } })).status, 200);
  assert.equal((await (await get()).json()).renderer_stage.status, 'ready');
  assert.equal((await runtime.GET(new Request('https://test.site/api/runtime'))).status, 401);
  db.close();
});

test('chunked blob registration validates the whole byte stream and protects an immutable URL', async () => {
  const stored = new Map();
  const reads = [];
  env.BUCKET = {
    async put(key, value) { stored.set(key, await new Response(value).arrayBuffer()); },
    async head(key) { return stored.has(key) ? {} : null; },
    async get(key) {
      reads.push(key);
      const item = stored.get(key);
      if (!item) return null;
      const response = new Response(item);
      return {body: response.body, text: () => response.text()};
    },
  };
  const put = (id, body, manifest = false) =>
    blobs.PUT(write('/api/blobs/' + id + (manifest ? '?manifest=1' : ''), 'PUT', body), {params: {id}});
  const parts = ['first', 'second', 'third'];
  const chunks = parts.map(digest);
  for (const [i, part] of parts.entries()) assert.equal((await put(chunks[i], part)).status, 200);
  const bytes = parts.join('');
  const id = digest(bytes);
  assert.equal((await put(id, 'null', true)).status, 400);
  const manifest = {chunks, total_size: bytes.length};
  assert.equal((await put(id, JSON.stringify(manifest), true)).status, 200);
  assert.equal((await put(id, JSON.stringify({...manifest, chunks: [...chunks].reverse()}), true)).status, 400);
  assert.equal((await put(id, JSON.stringify({...manifest, total_size: 1}), true)).status, 400);
  const get = () => blobs.GET(new Request('https://test.site/api/blobs/' + id), {params: {id}});
  assert.equal(await (await get()).text(), bytes);
  reads.length = 0;
  const slow = await get();
  const reader = slow.body.getReader();
  const first = await reader.read();
  assert.equal(new TextDecoder().decode(first.value), 'first');
  await reader.cancel();
  assert.ok(!reads.includes('blobs/' + chunks[2]), 'cancellation left the last chunk unread');
});
