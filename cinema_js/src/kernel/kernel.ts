// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A kernel host with every request kind: show, load, scripts and inspection.

import type { GolfModule } from './golf-types.ts';
import { KernelHost } from './host.ts';
import { registerInspect } from './inspect.ts';
import { registerLoad } from './load.ts';
import type { ModuleLoader } from './module-loader.ts';
import { ScriptHost } from './scripts.ts';

/** A kernel host that answers every request kind. */
export function createKernel(
  golf: GolfModule,
  mode: 'worker' | 'page',
  loader: ModuleLoader,
): KernelHost {
  const host = new KernelHost(golf, mode);
  registerLoad(host);
  registerInspect(host);
  new ScriptHost(host, loader);
  return host;
}
