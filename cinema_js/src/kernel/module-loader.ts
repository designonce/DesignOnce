// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Loading a script's text as an ES module (DESIGN.md §7.6).

/** Loads module text and gives its exports. `url` gives a URL that other module text can import. */
export interface ModuleLoader {
  load(text: string): Promise<Record<string, unknown>>;
  url(text: string): string;
}

/** The browser's loader: a `blob:` URL and `import()`. */
export const blobModuleLoader: ModuleLoader = {
  url: (text) => URL.createObjectURL(new Blob([text], { type: 'text/javascript' })),
  async load(text) {
    const url = this.url(text);
    try {
      return await import(/* @vite-ignore */ url);
    } finally {
      URL.revokeObjectURL(url);
    }
  },
};

/** A `data:` URL loader, for Node, which does not import `blob:` URLs. */
export const dataModuleLoader: ModuleLoader = {
  url: (text) => `data:text/javascript,${encodeURIComponent(text)}`,
  load(text) {
    return import(this.url(text));
  },
};
