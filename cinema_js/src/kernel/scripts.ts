// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Scripts in the kernel (DESIGN.md §7.6). A script is module text that imports from `golf`, or a
// function given the same names. Its exports become methods the page calls; each run or call is one
// kernel request, so the viewer gets one set of changes for it.

import { invalid, ViewerError } from '../core/errors.ts';
import type { GolfLocation, GolfPart } from './golf-types.ts';
import type { KernelHost } from './host.ts';
import type { ModuleLoader } from './module-loader.ts';
import type { ShowOptions } from './tree.ts';

/** Names the kernel gives every script; a script cannot export them. */
const RESERVED = ['show', 'remove', 'model'];

const IDENTIFIER = /^[A-Za-z_$][\w$]*$/;

/**
 * Points the specifier `golf` of each import at `golfUrl`. A relative specifier is refused: the
 * script has no folder.
 */
export function rewriteGolfImport(text: string, golfUrl: string): string {
  return text.replace(
    /\b(from|import)(\s*\(?\s*)(['"])([^'"\n]+)\3/g,
    (whole, word: string, gap: string, quote: string, specifier: string) => {
      if (specifier === 'golf') {
        return `${word}${gap}${quote}${golfUrl}${quote}`;
      }
      if (specifier.startsWith('./') || specifier.startsWith('../')) {
        throw invalid('script', `a script cannot import ${specifier}: it can import only 'golf'`);
      }
      return whole;
    },
  );
}

/** A run request: module text, or a function's source, with a timeout in milliseconds. */
export type RunRequest = {
  name: string;
  text?: string;
  fn?: string;
  args?: unknown;
  timeout?: number;
};

type ScriptNames = {
  show: (part: GolfPart, name: string, options?: ScriptShowOptions) => void;
  remove: (name: string, options?: { model?: string }) => void;
  model: (name: string) => { part(name: string): GolfPart | undefined; parts(): string[] };
};

type ScriptShowOptions = {
  model?: string;
  color?: string;
  group?: string;
  at?: GolfLocation[];
};

const registryKey = '__cinemaScriptGolf';
let runs = 0;

/** Runs scripts and calls their exports, through kernel requests. */
export class ScriptHost {
  private readonly host: KernelHost;
  private readonly loader: ModuleLoader;
  private readonly scripts = new Map<string, Record<string, unknown>>();

  constructor(host: KernelHost, loader: ModuleLoader) {
    this.host = host;
    this.loader = loader;
    host.register('run', (p) => this.run(p as RunRequest));
    host.register('call', (p) => {
      const { name, exportName, args } = p as { name: string; exportName: string; args: unknown[] };
      return this.call(name, exportName, args);
    });
  }

  /** Runs a script. Its own model has the script's name. A failed run leaves no model behind. */
  async run(request: RunRequest): Promise<{ exports: string[] }> {
    const hadModel = this.host.model(request.name) !== undefined;
    try {
      const exports = await withTimeout(this.load(request), request.timeout, request.name);
      const names = Object.keys(exports).filter((key) => typeof exports[key] === 'function');
      const reserved = names.find((key) => RESERVED.includes(key));
      if (reserved) {
        throw invalid('script', `${request.name} exports ${reserved}, a name the kernel gives`);
      }
      this.scripts.set(request.name, exports);
      return { exports: names };
    } catch (error) {
      if (!hadModel) {
        this.host.dropModel(request.name);
      }
      throw error;
    }
  }

  /** Calls one export of a script that ran, and waits for it when it is `async`. */
  async call(name: string, exportName: string, args: unknown[] = []): Promise<unknown> {
    const fn = this.scripts.get(name)?.[exportName];
    if (typeof fn !== 'function') {
      throw new ViewerError('NotFound', `script ${name} has no export ${exportName}`);
    }
    return await fn(...args);
  }

  private async load(request: RunRequest): Promise<Record<string, unknown>> {
    const names = this.scriptNames(request.name);
    const golf = { ...this.golfNames(), ...names };
    if (this.host.mode === 'worker') {
      Object.assign(globalThis, golf);
    }
    if (request.fn !== undefined) {
      const fn = new Function(`return (${request.fn});`)() as (
        golf: unknown,
        args: unknown,
      ) => unknown;
      const result = await fn(golf, request.args);
      return (result ?? {}) as Record<string, unknown>;
    }
    if (request.text === undefined) {
      throw invalid('script', 'needs text or fn');
    }
    // One count for the whole page: module URLs are cached by text, so each run's must differ.
    runs += 1;
    const key = `run${runs}`;
    const scope = globalThis as Record<string, unknown>;
    if (!scope[registryKey]) {
      scope[registryKey] = {};
    }
    const registry = scope[registryKey] as Record<string, unknown>;
    registry[key] = golf;
    const exported = Object.keys(golf).filter((n) => IDENTIFIER.test(n) && n !== 'default');
    const golfModule = [
      `const g = globalThis.${registryKey}.${key};`,
      `export const { ${exported.join(', ')} } = g;`,
    ].join('\n');
    const golfUrl = this.loader.url(golfModule);
    try {
      return await this.loader.load(rewriteGolfImport(request.text, golfUrl));
    } finally {
      delete registry[key];
      if (golfUrl.startsWith('blob:')) {
        URL.revokeObjectURL(golfUrl);
      }
    }
  }

  private golfNames(): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(this.host.golf)) {
      out[key] = (this.host.golf as unknown as Record<string, unknown>)[key];
    }
    return out;
  }

  private scriptNames(script: string): ScriptNames {
    const host = this.host;
    return {
      show(part, name, options = {}) {
        const { model = script, ...rest } = options;
        host.showPart(model, name, part, rest as ShowOptions);
      },
      remove(name, options = {}) {
        host.removePart(options.model ?? script, name);
      },
      model(name) {
        const tree = host.model(name);
        if (!tree) {
          throw new ViewerError('NotFound', `the kernel has no model ${name}`);
        }
        return {
          part: (part) => tree.forkPart(part),
          parts: () => tree.allDefinitions().map((d) => d.name),
        };
      },
    };
  }
}

async function withTimeout<T>(work: Promise<T>, ms: number | undefined, name: string): Promise<T> {
  if (!ms) {
    return work;
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new ViewerError('InvalidValue', `script ${name} took more than ${ms} ms`)),
      ms,
    );
  });
  try {
    return await Promise.race([work, late]);
  } finally {
    clearTimeout(timer);
  }
}
