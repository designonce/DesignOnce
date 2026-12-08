// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `golf`: the golf_js module on the page (DESIGN.md §5.2). It loads when first asked for, through
// `await golf.ready`, because golf's WASM is large. In page mode the kernel uses this same module, so
// a page's parts and the kernel's are the same values.

import { ViewerError } from '../core/errors.ts';
import type { GolfModule } from '../kernel/golf-types.ts';
import { kernelDir, kernelFile, loadGolfModule, startGolf } from '../kernel/wasm-loader.ts';

let activeBase = kernelDir();
const modules = new Map<string, Promise<GolfModule>>();
let loaded: GolfModule | undefined;

/** Select the kernel directory used by the public `golf` proxy in page mode. */
export function usePageGolfBase(base: string): void {
  if (activeBase === base) return;
  activeBase = base;
  modules
    .get(base)
    ?.then((module) => {
      if (activeBase === base) loaded = module;
    })
    .catch(() => {});
}

/** golf_js on the page, loaded once per kernel directory. */
export function pageGolf(base: string = activeBase): Promise<GolfModule> {
  let loading = modules.get(base);
  if (!loading) {
    loading = loadGolfModule(base).then((module) =>
      startGolf(kernelFile('golf_js.js', base), module),
    );
    modules.set(base, loading);
    void loading.catch(() => {
      if (modules.get(base) === loading) modules.delete(base);
    });
  }
  return loading.then((module) => {
    if (activeBase === base) loaded = module;
    return module;
  });
}

/** Uses a golf module that is already loaded, as the Node tests do. */
export function setPageGolf(module: GolfModule): void {
  loaded = module;
  modules.set(activeBase, Promise.resolve(module));
}

/** golf_js's names, once `golf.ready` has resolved. */
export const golf = new Proxy({} as GolfModule & { readonly ready: Promise<GolfModule> }, {
  get(_, name) {
    if (name === 'ready') {
      return pageGolf();
    }
    if (!loaded) {
      throw new ViewerError('NotFound', `golf.${String(name)}: await golf.ready first`);
    }
    return (loaded as unknown as Record<string | symbol, unknown>)[name];
  },
});
