// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { sessionFor } from '../../src/api/session.ts';
import { kernelBaseUrl, kernelDir, loadWasmBeside } from '../../src/kernel/wasm-loader.ts';

const wasm = Uint8Array.from([0, 97, 115, 109, 1, 0, 0, 0]);
const base64 = 'AGFzbQEAAAA=';
const base = 'https://cdn.jsdelivr.net/npm/@design-once/golf-js@1.2.3/';

test('kernel location: explicit, matching npm version, or bundled directory', () => {
  const cinema = 'https://cdn.jsdelivr.net/npm/@design-once/cinema-js@1.2.3/cinema.js';
  assert.equal(kernelBaseUrl(cinema), base);
  assert.equal(kernelBaseUrl(`${cinema}?folder=/other/`), base);
  assert.equal(
    kernelBaseUrl('https://x.test/cinema.js', 'https://x.test/kernel?t=/part/'),
    'https://x.test/kernel/?t=/part/',
  );
  assert.equal(kernelDir('./kernel'), new URL('../../src/kernel/kernel/', import.meta.url).href);
  assert.equal(sessionFor('page'), sessionFor('page', { kernelBaseUrl: kernelDir() }));
  assert.equal(
    sessionFor('page', { kernelBaseUrl: './kernel' }),
    sessionFor('page', { kernelBaseUrl: kernelDir('./kernel') }),
  );
  assert.equal(
    kernelBaseUrl('https://unpkg.com/@design-once/cinema-js@1.2.3/dist/cinema.js'),
    'https://unpkg.com/@design-once/golf-js@1.2.3/dist/',
  );
  assert.equal(kernelBaseUrl(cinema, 'https://mirror.test/kernel'), 'https://mirror.test/kernel/');
  assert.equal(
    kernelBaseUrl('https://example.test/viewer/cinema.js'),
    'https://example.test/viewer/',
  );
  assert.equal(
    kernelBaseUrl('https://example.test/viewer/cinema.js', './kernel'),
    'https://example.test/viewer/kernel/',
  );
  assert.equal(
    kernelBaseUrl('https://example.test/@design-once/cinema-js/cinema.js'),
    'https://example.test/@design-once/cinema-js/',
  );
});

test('range and tag Cinema URLs require an exact version unless assets override it', () => {
  for (const version of ['0', 'latest', '^1.2', '1.2', '01.2.3', '1.2.3-beta..2']) {
    const url = `https://cdn.jsdelivr.net/npm/@design-once/cinema-js@${version}/cinema.js`;
    assert.throws(
      () => kernelBaseUrl(url),
      (e: unknown) =>
        e instanceof Error &&
        e.message.includes('exact version') &&
        e.message.includes('assets.kernelBaseUrl'),
    );
    assert.equal(kernelBaseUrl(url, 'https://other.test/kernel'), 'https://other.test/kernel/');
  }
  assert.equal(
    kernelBaseUrl('https://x.test/@design-once/cinema-js@1.2.3-dev.123/cinema.js'),
    'https://x.test/@design-once/golf-js@1.2.3-dev.123/',
  );
  assert.equal(
    kernelBaseUrl('https://x.test/@design-once/cinema-js@1.2.3+build/cinema.js'),
    'https://x.test/@design-once/golf-js@1.2.3+build/',
  );
});

test('binary with WASM media type compiles by streaming without importing base64', async (t) => {
  const urls: string[] = [];
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    urls.push(url);
    return new Response(wasm, { headers: { 'content-type': 'application/wasm; charset=binary' } });
  });
  const streaming = t.mock.method(WebAssembly, 'compileStreaming', async () =>
    WebAssembly.compile(wasm),
  );
  const module = await loadWasmBeside('golf_js', base, async () => {
    throw new Error('unexpected import');
  });
  assert.ok(module instanceof WebAssembly.Module);
  assert.deepEqual(urls, [`${base}golf_js_bg.wasm`]);
  assert.equal(streaming.mock.callCount(), 1);
});

test('other media type compiles the array buffer; failed binary compilation falls back once', async (t) => {
  let imports = 0;
  const fetchMock = t.mock.method(globalThis, 'fetch', async () => new Response(wasm));
  const streaming = t.mock.method(WebAssembly, 'compileStreaming', async () => {
    throw new Error('streaming should not run');
  });
  assert.ok((await loadWasmBeside('golf_js', base)) instanceof WebAssembly.Module);
  assert.equal(streaming.mock.callCount(), 0);
  fetchMock.mock.restore();
  t.mock.method(globalThis, 'fetch', async () => new Response('invalid wasm'));
  assert.ok(
    (await loadWasmBeside('golf_js', base, async (url) => {
      assert.equal(url, `${base}golf_js_wasm.js`);
      imports++;
      return { default: base64 };
    })) instanceof WebAssembly.Module,
  );
  assert.equal(imports, 1);
});

test('blocked binary fetch uses base64; both failures name both assets and errors', async (t) => {
  let fetches = 0;
  t.mock.method(globalThis, 'fetch', async () => {
    fetches++;
    throw new Error('connect-src blocked');
  });
  assert.ok(
    (await loadWasmBeside('golf_js', base, async () => ({ default: base64 }))) instanceof
      WebAssembly.Module,
  );
  await assert.rejects(
    loadWasmBeside('golf_js', base, async () => {
      throw new Error('script-src blocked');
    }),
    (error: unknown) =>
      error instanceof Error &&
      error.message.includes(`${base}golf_js_bg.wasm: Error: connect-src blocked`) &&
      error.message.includes(`${base}golf_js_wasm.js: Error: script-src blocked`) &&
      (error.cause as { binary: Error; base64: Error }).binary.message === 'connect-src blocked' &&
      (error.cause as { binary: Error; base64: Error }).base64.message === 'script-src blocked',
  );
  assert.equal(fetches, 2);
});

test('non-200 binary responses fall back even if their body contains valid WASM', async (t) => {
  t.mock.method(globalThis, 'fetch', async () => new Response(wasm, { status: 404 }));
  const module = await loadWasmBeside('golf_js', base, async () => ({ default: base64 }));
  assert.ok(module instanceof WebAssembly.Module);
});
