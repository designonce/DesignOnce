// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The kernel in a worker (DESIGN.md §7.1). The page starts it from a `blob:` URL that imports this
// file, then sends `init` with golf's compiled WASM and the URL of `golf_js.js`.

import type { KernelHost } from './host.ts';
import { createKernel } from './kernel.ts';
import { blobModuleLoader } from './module-loader.ts';
import { errorRecord, type Reply, type Request, transfersOf } from './protocol.ts';
import { startGolf } from './wasm-loader.ts';

type WorkerScope = {
  postMessage(message: unknown, transfer?: Transferable[]): void;
  onmessage: ((event: { data: Request }) => void) | null;
};

const scope = globalThis as unknown as WorkerScope;
let host: KernelHost | undefined;

const send = (message: Reply | object) => scope.postMessage(message, transfersOf(message));

scope.onmessage = async ({ data: request }) => {
  if (request.kind === 'init') {
    try {
      const { module, golfUrl } = request.payload as {
        module: WebAssembly.Module;
        golfUrl: string;
      };
      const golf = await startGolf(golfUrl, module);
      host = createKernel(golf, 'worker', blobModuleLoader);
      host.emit = send;
      send({ v: 1, id: request.id, kind: 'result', payload: null });
    } catch (error) {
      send({ v: 1, id: request.id, kind: 'error', payload: errorRecord(error) });
    }
    return;
  }
  if (!host) {
    send({ v: 1, id: request.id, kind: 'error', payload: errorRecord(new Error('no init')) });
    return;
  }
  send(await host.handle(request));
};
