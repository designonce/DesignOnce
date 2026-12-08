// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Face references a reader can copy and paste into a chat with any agent, for pages with no other
// way to reach it: `plate v3 Face(12v4)`, the part's name (quoted where it has spaces), the run
// version where the page gives it, and the face id, with the feature that holds the face after it.
type GolfModel = { object: { name: string } };

/** What a page tells references about a model: the run version and the named groups of faces. */
export interface ReferenceSource {
  /** The golf-live run version the model was written by, such as 3. */
  version?: number | string;
  /** Named groups of face ids, such as `{"boss 1": ["Face(4v1)", "Face(5v1)"]}`. */
  features?: Record<string, readonly string[]>;
}

const sources = new WeakMap<GolfModel, ReferenceSource>();

/** Sets the version and features that references to `model`'s faces carry. */
export function setReferenceSource(model: GolfModel, source: ReferenceSource): void {
  sources.set(model, source);
}

/** The features of `model` that hold `faceId`. */
export function featuresOf(model: GolfModel, faceId: string): string[] {
  return Object.entries(sources.get(model)?.features ?? {})
    .filter(([, ids]) => ids.includes(faceId))
    .map(([name]) => name);
}

/** A part as text: its name, quoted where it has spaces, and ` v3` where the page gave the version. */
function partReference(model: GolfModel): string {
  const name = model.object.name || 'part',
    version = sources.get(model)?.version;
  return `${/^[\w.-]+$/.test(name) ? name : JSON.stringify(name)}${version === undefined ? '' : ` v${version}`}`;
}

/** One face as text: `plate v3 Face(12v4)`, then ` (boss 1)` where a feature holds it. */
export function faceReference(model: GolfModel, faceId: string): string {
  const features = featuresOf(model, faceId);
  return `${partReference(model)} ${faceId}${features.length ? ` (${features.join(', ')})` : ''}`;
}

/**
 * Several faces: one line for each run of faces of one part with the same features, naming the part
 * once, as `plate v3 Face(1v1), Face(2v1) (boss 1)`.
 */
export function faceReferences(
  faces: readonly { model: GolfModel; faceId: string }[],
  separator = '\n',
): string {
  const lines: Array<{ model: GolfModel; features: string; ids: string[] }> = [];
  for (const { model, faceId } of faces) {
    const features = featuresOf(model, faceId).join(', '),
      last = lines.at(-1);
    if (last && last.model === model && last.features === features) last.ids.push(faceId);
    else lines.push({ model, features, ids: [faceId] });
  }
  return lines
    .map(
      ({ model, features, ids }) =>
        `${partReference(model)} ${ids.join(', ')}${features ? ` (${features})` : ''}`,
    )
    .join(separator);
}

/**
 * Puts `text` on the clipboard. Resolves false where the page may not write to it, as in some
 * sandboxed frames; show the text to select by hand then.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    /* try the older way */
  }
  const area = document.createElement('textarea');
  area.value = text;
  area.setAttribute('readonly', '');
  area.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0';
  document.body.append(area);
  area.select();
  try {
    return document.execCommand('copy');
  } catch {
    return false;
  } finally {
    area.remove();
  }
}
