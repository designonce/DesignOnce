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

function write(path, method, body) {
  return new Request('https://test.site' + path, {
    method, body, headers: {'X-Golf-Write-Key': 'test'},
  });
}

test('event writes validate JSON shape and a fresh reader starts at the latest complete state', async () => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE golf_events (cursor INTEGER PRIMARY KEY, event_id TEXT UNIQUE, schema INTEGER, at INTEGER, type TEXT, payload_json TEXT, payload_sha256 TEXT)');
  env.DB = {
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
  for (const json of ['null', '[]', '1']) {
    assert.equal((await events.POST(write('/api/events', 'POST', json))).status, 400);
  }
  for (const [id, type] of ['state_changed','activity_finished','state_changed','thread_closed'].entries()) {
    const body = JSON.stringify({id: String(id), type, data: {id}});
    assert.equal((await events.POST(write('/api/events','POST',body))).status, 200);
  }
  const read = async query => (await events.GET(new Request('https://test.site/api/events?' + query))).json();
  const bootstrap = await read('from=latest_snapshot&limit=1');
  assert.deepEqual(bootstrap.events.map(e => e.id), ['2']);
  assert.equal(bootstrap.has_more, true);
  assert.deepEqual((await read('after=' + bootstrap.cursor)).events.map(e => e.id), ['3']);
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
