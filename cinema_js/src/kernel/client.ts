// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The page's side of the kernel (DESIGN.md §7.1, §7.5): requests matched to replies by id, events,
// and what happens when the kernel is lost.

import { ViewerError } from '../core/errors.ts';
import {
  type ErrorRecord,
  type KernelEvent,
  type Reply,
  type Request,
  type RequestKind,
  rebuildError,
  type Transport,
} from './protocol.ts';
import { kernelDir, kernelFile, loadGolfModule } from './wasm-loader.ts';

type Pending = {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer?: ReturnType<typeof setTimeout>;
};

/** Sends requests to the kernel and passes on its events. */
export class KernelClient {
  readonly mode: 'worker' | 'page';
  private readonly factory: () => Promise<Transport>;
  private transport: Promise<Transport> | undefined;
  private readonly pending = new Map<number, Pending>();
  private readonly models = new Set<string>();
  private nextId = 1;
  private changeHandlers: Array<(event: KernelEvent) => void> = [];
  private lostHandlers: Array<(models: string[]) => void> = [];

  /** `factory` makes a ready transport: a new one after the kernel is lost. */
  constructor(factory: () => Promise<Transport>, mode: 'worker' | 'page') {
    this.factory = factory;
    this.mode = mode;
  }

  /** Sends a request. A `run` with a `timeout` loses the kernel when no reply comes in time. */
  async request<T>(kind: RequestKind, payload: unknown, transfer?: ArrayBuffer[]): Promise<T> {
    const timeout = (payload as { timeout?: number } | null)?.timeout;
    if (kind === 'run' && timeout !== undefined && this.mode === 'page') {
      throw new ViewerError(
        'CapabilityMissing',
        'a timeout needs worker mode: a script on the page cannot be stopped',
      );
    }
    const model = (payload as { model?: unknown; name?: unknown } | null)?.model;
    if (typeof model === 'string') {
      this.models.add(model);
    } else if (kind === 'run') {
      this.models.add(String((payload as { name: unknown }).name));
    }
    const transport = await this.connect();
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      const entry: Pending = { resolve: resolve as (value: unknown) => void, reject };
      if (kind === 'run' && timeout !== undefined) {
        entry.timer = setTimeout(
          () => this.lose(`the script took more than ${timeout} ms`),
          timeout,
        );
      }
      this.pending.set(id, entry);
      const request: Request = { v: 1, id, kind, payload };
      transport.post(request, transfer);
    });
  }

  /** Receives the kernel's `changes` and `tree` events. */
  onChanges(handler: (event: KernelEvent) => void): void {
    this.changeHandlers.push(handler);
  }

  /** Receives the names of the models the kernel held when it was lost. */
  onLost(handler: (models: string[]) => void): void {
    this.lostHandlers.push(handler);
  }

  /** Stops the kernel. */
  close(): void {
    const transport = this.transport;
    this.transport = undefined;
    transport?.then((t) => t.close()).catch(() => {});
  }

  private connect(): Promise<Transport> {
    if (!this.transport) {
      const made = this.factory().then((transport) => {
        transport.onMessage((message) => this.receive(message));
        transport.onFailure((reason) => {
          if (this.transport === made) {
            this.lose(reason);
          }
        });
        return transport;
      });
      this.transport = made;
      made.catch(() => {
        if (this.transport === made) {
          this.transport = undefined;
        }
      });
    }
    return this.transport;
  }

  private receive(message: unknown): void {
    const m = message as Reply | KernelEvent;
    if (!('id' in m)) {
      const model = (m.payload as { model?: string } | null)?.model;
      if (model) {
        this.models.add(model);
      }
      for (const handler of this.changeHandlers) {
        handler(m);
      }
      return;
    }
    if (m.kind === 'progress') {
      return;
    }
    const entry = this.pending.get(m.id);
    if (!entry) {
      return;
    }
    this.pending.delete(m.id);
    clearTimeout(entry.timer);
    if (m.kind === 'result') {
      entry.resolve(m.payload);
    } else {
      entry.reject(rebuildError(m.payload as ErrorRecord));
    }
  }

  /** The kernel is gone: every waiting request fails, and the next request starts a new one. */
  private lose(reason: string): void {
    this.close();
    const waiting = [...this.pending.values()];
    this.pending.clear();
    for (const entry of waiting) {
      clearTimeout(entry.timer);
      entry.reject(new ViewerError('KernelLost', `the kernel stopped: ${reason}`));
    }
    const models = [...this.models];
    this.models.clear();
    for (const handler of this.lostHandlers) {
      handler(models);
    }
  }
}

/** A transport to a kernel in a worker, started from a `blob:` URL that imports `worker.js`. */
export async function workerTransport(
  base: string = kernelDir(),
  startupTimeoutMs = 60_000,
): Promise<Transport> {
  const module = await loadGolfModule(base);
  // A static import from a blob worker is checked against worker-src in Claude artifacts.
  const source = `try { await import(${JSON.stringify(kernelFile('worker.js', import.meta.url))}); postMessage({ id: -1, kind: 'ready' }); } catch (e) { postMessage({ id: -1, kind: 'failed', message: String(e?.stack || e) }); }`;
  const url = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }));
  const worker = new Worker(url, { type: 'module' });
  URL.revokeObjectURL(url);
  const failures: Array<(reason: string) => void> = [];
  const fail = (reason: string) => {
    for (const handler of failures) {
      handler(reason);
    }
  };
  worker.onerror = (event) => fail(event.message || 'the worker failed');
  worker.onmessageerror = () => fail('a message could not be read');
  const transport: Transport = {
    post: (message, transfer) => worker.postMessage(message, transfer ?? []),
    onMessage: (handler) => {
      worker.addEventListener('message', (event) => handler(event.data));
    },
    onFailure: (handler) => {
      failures.push(handler);
    },
    close: () => worker.terminate(),
  };
  // `init` is answered before any other request is sent.
  try {
    await new Promise<void>((resolve, reject) => {
      const cleanup = () => {
        clearTimeout(timer);
        worker.removeEventListener('message', once);
        worker.removeEventListener('error', failed);
      };
      const failed = (event: ErrorEvent) => {
        cleanup();
        reject(new Error(`Cinema JS worker could not load: ${event.message || 'unknown error'}`));
      };
      const once = (event: MessageEvent) => {
        if (event.data?.id === -1 && event.data.kind === 'failed') {
          cleanup();
          reject(new Error(`Cinema JS worker could not load: ${event.data.message}`));
        } else if (event.data?.id === -1 && event.data.kind === 'ready') {
          worker.postMessage({
            v: 1,
            id: 0,
            kind: 'init',
            payload: { module, golfUrl: kernelFile('golf_js.js', base) },
          });
        } else if (event.data?.id === 0) {
          cleanup();
          if (event.data.kind === 'result') resolve();
          else reject(rebuildError(event.data.payload));
        }
      };
      const timer = setTimeout(() => {
        cleanup();
        reject(new ViewerError('KernelLost', 'Cinema JS worker startup timed out'));
      }, startupTimeoutMs);
      worker.addEventListener('error', failed);
      worker.addEventListener('message', once);
    });
    return transport;
  } catch (error) {
    worker.terminate();
    throw error;
  }
}

/** Messages as direct calls to a kernel host. */
export function directTransport(host: {
  close?(): void;
  handle(request: Request): Promise<Reply>;
  emit: (event: KernelEvent) => void;
}): Transport {
  let receive: (message: unknown) => void = () => {};
  host.emit = (event) => receive(event);
  return {
    post: (message) => {
      host.handle(message as Request).then((reply) => receive(reply));
    },
    onMessage: (handler) => {
      receive = handler;
    },
    onFailure: () => {},
    close: () => host.close?.(),
  };
}
