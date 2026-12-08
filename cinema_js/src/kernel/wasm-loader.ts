// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Getting WASM to the page (DESIGN.md §7.7). The kernel files live beside cinema.js in bundled
// pages, or in the matching golf-js package when cinema.js comes from a versioned npm CDN URL.

import type { GolfModule } from './golf-types.ts';

const number = '(?:0|[1-9][0-9]*)';
const prerelease = '(?:0|[1-9][0-9]*|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)';
const exactVersion = new RegExp(
  `^${number}\\.${number}\\.${number}(?:-${prerelease}(?:\\.${prerelease})*)?(?:\\+[0-9A-Za-z-]+(?:\\.[0-9A-Za-z-]+)*)?$`,
);

/** Resolve the kernel directory once, so the JS and both WASM choices use the same version. */
export function kernelBaseUrl(cinemaUrl: string = import.meta.url, explicit?: string): string {
  if (explicit !== undefined) {
    const url = new URL(explicit, cinemaUrl);
    if (!url.pathname.endsWith('/')) url.pathname += '/';
    return url.href;
  }
  const url = new URL(cinemaUrl);
  const match = /@design-once\/cinema-js@([^/]+)\//.exec(url.pathname);
  if (match) {
    const version = match[1];
    if (!exactVersion.test(version)) {
      throw new Error(
        `Cinema JS URL uses ${version}: load an exact version of @design-once/cinema-js or set assets.kernelBaseUrl`,
      );
    }
    url.pathname = url.pathname.replace(match[0], `@design-once/golf-js@${version}/`);
  }
  return new URL('.', url).href;
}

/** Resolve the default using this module's URL, including in unbundled source. */
export function kernelDir(explicit?: string): string {
  return kernelBaseUrl(import.meta.url, explicit);
}

/** The URL of a kernel file. */
export function kernelFile(name: string, base: string = kernelDir()): string {
  return new URL(name, base).href;
}

/** Import the base64 module without a static cross-origin dependency. */
const importBase64 = (url: string): Promise<{ default: string }> => import(/* @vite-ignore */ url);

/** Fetch and compile the binary first; fall back once to the base64 module on any failure. */
export async function loadWasmBeside(
  name: string,
  base: string = kernelDir(),
  importModule: (url: string) => Promise<{ default: string }> = importBase64,
): Promise<WebAssembly.Module> {
  const binaryUrl = kernelFile(`${name}_bg.wasm`, base);
  const base64Url = kernelFile(`${name}_wasm.js`, base);
  let binaryError: unknown;
  try {
    const response = await fetch(binaryUrl);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const module =
      response.headers.get('content-type')?.split(';', 1)[0].trim().toLowerCase() ===
      'application/wasm'
        ? await WebAssembly.compileStreaming(response)
        : await WebAssembly.compile(await response.arrayBuffer());
    console.info(`Cinema JS kernel: binary ${binaryUrl}`);
    return module;
  } catch (error) {
    binaryError = error;
  }
  try {
    const text = (await importModule(base64Url)).default;
    const module = await WebAssembly.compile(decodeBase64(text));
    console.info(`Cinema JS kernel: base64 ${base64Url}`);
    return module;
  } catch (error) {
    throw new Error(
      `Cinema JS kernel could not load from ${base}: binary ${binaryUrl}: ${String(binaryError)}; base64 ${base64Url}: ${String(error)}`,
      { cause: { binary: binaryError, base64: error } },
    );
  }
}

/** golf's compiled WASM. */
export function loadGolfModule(base: string = kernelDir()): Promise<WebAssembly.Module> {
  return loadWasmBeside('golf_js', base);
}

/**
 * golf_js from its URL, started with a compiled module. The start is asynchronous: browsers refuse
 * to instantiate a module larger than 8 MB synchronously on the page's thread.
 */
export async function startGolf(golfUrl: string, module: WebAssembly.Module): Promise<GolfModule> {
  const golf = (await import(/* @vite-ignore */ golfUrl)) as GolfModule & {
    default(options: { module_or_path: WebAssembly.Module }): Promise<unknown>;
  };
  await golf.default({ module_or_path: module });
  return golf;
}

/** Base64 text as bytes. */
export function decodeBase64(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}
