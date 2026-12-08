// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ViewerError } from '../../src/core/errors.ts';
import { KernelClient, workerTransport } from '../../src/kernel/client.ts';
import type { Request, Transport } from '../../src/kernel/protocol.ts';

/** An in-memory transport: the test answers requests by hand. */
const fakeKernel = () => {
  const made: Array<{ sent: Request[]; reply: (m: unknown) => void; fail: (r: string) => void }> =
    [];
  const factory = async (): Promise<Transport> => {
    let receive: (m: unknown) => void = () => {};
    let failure: (r: string) => void = () => {};
    const entry = {
      sent: [] as Request[],
      reply: (m: unknown) => receive(m),
      fail: (r: string) => failure(r),
    };
    made.push(entry);
    return {
      post: (m) => entry.sent.push(m as Request),
      onMessage: (h) => {
        receive = h;
      },
      onFailure: (h) => {
        failure = h;
      },
      close: () => {},
    };
  };
  return { made, factory };
};

const lost = (error: unknown) => error instanceof ViewerError && error.code === 'KernelLost';

test('blob worker reports import failures and startup times out before or after ready', async (t) => {
  const wasm = Uint8Array.from([0, 97, 115, 109, 1, 0, 0, 0]);
  t.mock.method(globalThis, 'fetch', async () => new Response(wasm));
  let source: Blob | undefined;
  t.mock.method(URL, 'createObjectURL', (blob: Blob) => {
    source = blob;
    return 'blob:test';
  });
  t.mock.method(URL, 'revokeObjectURL', () => {});
  class FakeWorker {
    static made: FakeWorker[] = [];
    onerror: ((event: ErrorEvent) => void) | null = null;
    onmessageerror: (() => void) | null = null;
    listeners = new Map<string, Set<(event: MessageEvent) => void>>();
    sent: unknown[] = [];
    terminated = false;
    constructor(_url: string, _options: WorkerOptions) {
      FakeWorker.made.push(this);
    }
    addEventListener(name: string, handler: (event: MessageEvent) => void): void {
      if (!this.listeners.has(name)) this.listeners.set(name, new Set());
      this.listeners.get(name)?.add(handler);
    }
    removeEventListener(name: string, handler: (event: MessageEvent) => void): void {
      this.listeners.get(name)?.delete(handler);
    }
    emit(data: unknown): void {
      for (const handler of this.listeners.get('message') ?? []) handler({ data } as MessageEvent);
    }
    postMessage(message: unknown): void {
      this.sent.push(message);
    }
    terminate(): void {
      this.terminated = true;
    }
  }
  const oldWorker = globalThis.Worker;
  globalThis.Worker = FakeWorker as unknown as typeof Worker;
  const waitWorker = async (index: number): Promise<FakeWorker> => {
    for (let i = 0; i < 100; i++) {
      if (FakeWorker.made[index]) return FakeWorker.made[index];
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    throw new Error('worker was not created');
  };
  try {
    const failure = workerTransport('https://x.test/kernel/');
    const first = await waitWorker(0);
    assert.ok(source);
    assert.match(
      await source.text(),
      /try \{ await import\(.+catch \(e\) \{ postMessage\(\{ id: -1, kind: 'failed'/,
    );
    first.emit({ id: -1, kind: 'failed', message: 'missing worker.js' });
    await assert.rejects(failure, /missing worker.js/);
    assert.ok(FakeWorker.made[0].terminated);

    const noReady = workerTransport('https://x.test/kernel/', 15);
    await assert.rejects(noReady, /startup timed out/);
    assert.ok(FakeWorker.made[1].terminated);

    const noInit = workerTransport('https://x.test/kernel/', 15);
    (await waitWorker(2)).emit({ id: -1, kind: 'ready' });
    assert.equal((FakeWorker.made[2].sent[0] as Request).kind, 'init');
    await assert.rejects(noInit, /startup timed out/);
    assert.ok(FakeWorker.made[2].terminated);

    const success = workerTransport('https://x.test/kernel/');
    (await waitWorker(3)).emit({ id: -1, kind: 'ready' });
    FakeWorker.made[3].emit({ id: 0, kind: 'result', payload: null });
    (await success).close();
    assert.ok(FakeWorker.made[3].terminated);
  } finally {
    globalThis.Worker = oldWorker;
  }
});

test('replies match requests by id, and a reply with an unknown id is ignored', async () => {
  const { made, factory } = fakeKernel();
  const client = new KernelClient(factory, 'worker');
  const a = client.request('info', { model: 'm' });
  const b = client.request('info', { model: 'm' });
  await new Promise((r) => setTimeout(r, 0));
  const [ra, rb] = made[0].sent;
  made[0].reply({ v: 1, id: 99, kind: 'result', payload: 'stray' });
  made[0].reply({ v: 1, id: rb.id, kind: 'result', payload: 'b' });
  made[0].reply({ v: 1, id: ra.id, kind: 'result', payload: 'a' });
  assert.deepEqual(await Promise.all([a, b]), ['a', 'b']);
});

test('a lost kernel fails waiting requests, names its models, and the next request restarts it', async () => {
  const { made, factory } = fakeKernel();
  const client = new KernelClient(factory, 'worker');
  let models: string[] = [];
  client.onLost((m) => {
    models = m;
  });
  const a = client.request('show', { model: 'm1' });
  const b = client.request('show', { model: 'm2' });
  await new Promise((r) => setTimeout(r, 0));
  made[0].fail('crashed');
  await assert.rejects(a, lost);
  await assert.rejects(b, lost);
  assert.deepEqual(models.sort(), ['m1', 'm2']);
  const c = client.request('info', { model: 'm1' });
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(made.length, 2);
  made[1].reply({ v: 1, id: made[1].sent[0].id, kind: 'result', payload: 1 });
  assert.equal(await c, 1);
});

test('a run past its timeout loses the kernel; on the page a timeout is refused', async () => {
  const { factory } = fakeKernel();
  const client = new KernelClient(factory, 'worker');
  await assert.rejects(client.request('run', { name: 's', text: '', timeout: 50 }), lost);
  const page = new KernelClient(factory, 'page');
  await assert.rejects(
    page.request('run', { name: 's', text: '', timeout: 50 }),
    (e: unknown) => e instanceof ViewerError && e.code === 'CapabilityMissing',
  );
});
