// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Reading a model file and the two optional files beside it, on the page (DESIGN.md §7.2).

import { invalid } from '../core/errors.ts';

/** A group of entities that `features.json` names. */
export type Feature = { part: string; name: string; ids: string[] };

/** What the files beside a model say. */
export type Sidecars = {
  version?: number;
  source?: string;
  features: Feature[];
  warnings: string[];
};

const B64 = '.b64.txt';

/** The bytes of a source and its file name. A name ending `.b64.txt` is base64 text. */
export async function readSource(
  source: string | URL | ArrayBuffer | Uint8Array | Blob,
  signal?: AbortSignal,
): Promise<{ name: string; bytes: Uint8Array }> {
  let name: string;
  let bytes: Uint8Array;
  if (typeof source === 'string' || source instanceof URL) {
    const url = String(source);
    name = decodeURIComponent(url.replace(/[?#].*$/, '').replace(/^.*\//, ''));
    const response = await fetch(url, signal ? { signal } : undefined);
    if (!response.ok) {
      throw invalid('source', `${url} answered ${response.status}`);
    }
    bytes = new Uint8Array(await response.arrayBuffer());
  } else if (source instanceof Uint8Array) {
    name = 'model';
    bytes = source;
  } else if (source instanceof ArrayBuffer) {
    name = 'model';
    bytes = new Uint8Array(source);
  } else {
    name = (source as Blob & { name?: string }).name ?? 'model';
    bytes = new Uint8Array(await source.arrayBuffer());
  }
  if (name.endsWith(B64)) {
    name = name.slice(0, -B64.length);
    const text = new TextDecoder().decode(bytes).replace(/\s+/g, '');
    try {
      bytes = Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
    } catch {
      throw invalid('source', `${name}${B64} is not base64`);
    }
  }
  return { name, bytes };
}

/** The names of the files beside a model: `bracket.step` has `bracket.model.json` and more. */
export function sidecarNames(modelFile: string): { model: string; features: string } {
  const stem = modelFile.replace(/\.b64\.txt$/, '').replace(/\.[^./]*$/, '');
  return { model: `${stem}.model.json`, features: `${stem}.features.json` };
}

/** Checks the two files' contents. Features of another run are left out, with a warning. */
export function readSidecars(model: unknown, features: unknown): Sidecars {
  const m = (model ?? {}) as { version?: number; source?: string };
  const f = (features ?? {}) as { version?: number; features?: Feature[] };
  const out: Sidecars = { version: m.version, source: m.source, features: [], warnings: [] };
  if (m.version !== undefined && f.version !== undefined && m.version !== f.version) {
    out.warnings.push(
      `features.json is for version ${f.version}, but the model is version ${m.version}: its features are not used`,
    );
    return out;
  }
  for (const feature of f.features ?? []) {
    if (typeof feature?.name === 'string' && Array.isArray(feature.ids)) {
      out.features.push({ part: String(feature.part ?? ''), name: feature.name, ids: feature.ids });
    } else {
      out.warnings.push('features.json has a feature without a name or ids');
    }
  }
  return out;
}

/** Fetches and checks the files beside a model URL. A missing file is no error. */
export async function fetchSidecars(modelUrl: string): Promise<Sidecars> {
  const names = sidecarNames(modelUrl.replace(/[?#].*$/, ''));
  const json = async (url: string): Promise<unknown> => {
    try {
      const response = await fetch(url);
      return response.ok ? await response.json() : undefined;
    } catch {
      return undefined;
    }
  };
  const [model, features] = await Promise.all([json(names.model), json(names.features)]);
  return readSidecars(model, features);
}

/** Whether `name` or the start of `bytes` looks like an OBJ file. */
export function isObj(name: string, bytes: Uint8Array): boolean {
  if (/\.obj$/i.test(name)) return true;
  const head = new TextDecoder().decode(bytes.subarray(0, 2048));
  const lines = head.split(/\r?\n/).filter((l) => l.trim() !== '' && !l.startsWith('#'));
  return (
    lines.length > 0 && lines.slice(0, 5).every((l) => /^(v|vn|vt|f|o|g|s|mtllib|usemtl)\s/.test(l))
  );
}
