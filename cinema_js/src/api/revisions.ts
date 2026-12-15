// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { DisplayEntry } from './display-layer.ts';
import type { Model, Node } from './model.ts';

/** A model or an occurrence inside a model (including an Instance). */
export type RevisionObject = Model | Node;
export interface RevisionStop {
  key: string;
  label: string;
  objects: readonly RevisionObject[];
  base: { model: string; path: string };
}
export interface RevisionPair {
  common: readonly RevisionObject[];
  removed: readonly RevisionObject[];
  added: readonly RevisionObject[];
  method: 'exact' | 'mesh';
  fallback: string | null;
  deviation: number | null;
  ignored: number;
  totals: { common: number; removed: number; added: number; net: number };
}
export interface RevisionState {
  position: number;
  from: string;
  to: string;
  fraction: number;
}
export interface RevisionOptions {
  stops: readonly RevisionStop[];
  pairs: readonly RevisionPair[];
  position?: number;
}
export interface RevisionController {
  readonly state: RevisionState;
  setPosition(position: number, options?: { commit?: boolean }): void;
  /** Temporarily releases revision masks while playback or a presentation owns the scene. */
  setSuspended(reason: 'playback' | 'presentation', on: boolean): void;
  dispose(): void;
}

/**
 * An immediate, viewer-owned override of one occurrence; authored styles are never changed.
 * `faceOpacity` and `edgeOpacity` multiply the authored opacity of the surfaces and of the edges.
 */
export type RevisionFrame = {
  color?: string;
  faceOpacity?: number;
  edgeOpacity?: number;
  visible?: boolean;
};

/** The colour removed material turns to between stops. */
export const REMOVED_COLOR = '#db2924';
/** The colour added material starts from between stops. */
export const ADDED_COLOR = '#2eb842';
/**
 * The part of a transition, at each end, over which a stop's own surfaces fade: leaving a stop
 * they fade out over `[0, SURFACE_FADE]`, and the next stop's fade in over `[1 - SURFACE_FADE, 1]`.
 */
export const SURFACE_FADE = 0.05;

/** The three kinds of difference region a pair has. */
export type RevisionRegion = 'common' | 'removed' | 'added';
/** Whether the surfaces of each kind of region are drawn; the slider's badges toggle them. */
export type RevisionRegions = Record<RevisionRegion, boolean>;

/**
 * A curve over a pair's fraction `u`, as points `[u, value]` in increasing `u`. It holds the first
 * value before the first point and the last value after the last one, and eases between
 * neighbouring points with smoothstep, so its slope is zero at each point and it has no corners.
 */
export type TransitionCurve = readonly (readonly [number, number])[];

/** Removed surface opacity: solid until 0.2, 0.65 at the middle, gone by 0.8. */
export const REMOVED_OPACITY: TransitionCurve = [
  [0.2, 1],
  [0.5, 0.65],
  [0.8, 0],
];
/** How far removed material has turned from the earlier base colour to red: fully by 0.4. */
export const REMOVED_TINT: TransitionCurve = [
  [0, 0],
  [0.4, 1],
];
/** Added surface opacity: none until 0.15, 0.65 at the middle, full by 0.75. */
export const ADDED_OPACITY: TransitionCurve = [
  [0.15, 0],
  [0.5, 0.65],
  [0.75, 1],
];
/** How far added material has turned from green to the later base colour: from 0.5, fully by 0.9. */
export const ADDED_TINT: TransitionCurve = [
  [0.5, 0],
  [0.9, 1],
];

/** The value of `curve` at `u`. */
export function curveAt(curve: TransitionCurve, u: number): number {
  if (u <= curve[0][0]) return curve[0][1];
  for (let i = 1; i < curve.length; i++) {
    const [u1, v1] = curve[i];
    if (u > u1) continue;
    const [u0, v0] = curve[i - 1];
    const t = (u - u0) / (u1 - u0);
    return v0 + (v1 - v0) * t * t * (3 - 2 * t);
  }
  return curve[curve.length - 1][1];
}

/** The frames of a transition from stop k (`prior`) to stop k + 1 (`latter`). */
export interface TransitionFrames {
  prior: RevisionFrame;
  latter: RevisionFrame;
  common: RevisionFrame;
  removed: RevisionFrame;
  added: RevisionFrame;
}

/**
 * The frames `u` of the way, 0 < u < 1, from a stop whose base colour is `before` to one whose
 * base colour is `after`. Only the stops' own models draw edges: the prior's follow the removed
 * opacity and the latter's the added opacity. The regions are surfaces only. The stops' surfaces
 * fade over the regions near either end, so nothing changes at once when the regions take over
 * from a stop or give way to one. Removed opacity is still 1 and added opacity already 1 there.
 */
export function transitionFrames(u: number, before: string, after: string): TransitionFrames {
  const clamp = (x: number) => Math.max(0, Math.min(1, x));
  const removed = curveAt(REMOVED_OPACITY, u);
  const added = curveAt(ADDED_OPACITY, u);
  return {
    prior: { faceOpacity: clamp(1 - u / SURFACE_FADE), edgeOpacity: removed },
    latter: { faceOpacity: clamp((u - (1 - SURFACE_FADE)) / SURFACE_FADE), edgeOpacity: added },
    // The shared region turns from the prior's base colour to the latter's, so it matches each
    // stop's surfaces where it meets them.
    common: { color: mixColor(before, after, u), faceOpacity: 1, edgeOpacity: 0 },
    removed: {
      color: mixColor(before, REMOVED_COLOR, curveAt(REMOVED_TINT, u)),
      faceOpacity: removed,
      edgeOpacity: 0,
    },
    added: {
      color: mixColor(ADDED_COLOR, after, curveAt(ADDED_TINT, u)),
      faceOpacity: added,
      edgeOpacity: 0,
    },
  };
}

/**
 * Assemble the temporary display entries for one slider frame. Every instance of `models`, which
 * are all the models the viewer shows, is hidden but the stop's objects at a stop, and but the
 * stops' and regions' objects between stops. With the comparison turned off (`shown` false) only
 * the regions' objects that are no stop's objects stay hidden, and the user's own visibility
 * shows the rest. While `suspended` the frame hides nothing.
 */
export function revisionFrameEntries(
  stops: readonly RevisionStop[],
  pairs: readonly RevisionPair[],
  position: number,
  models: ReadonlySet<string>,
  paths: ReadonlyMap<RevisionObject, { model: string; path: string }>,
  regions: Readonly<RevisionRegions>,
  shown: boolean,
  suspended: boolean,
  instances: (model: string, path: string) => readonly { path: string; part?: string }[],
  target: (model: string, path: string) => RevisionObject,
  baseColor: (base: RevisionStop['base']) => string,
): DisplayEntry[] {
  const frames = new Map<string, { model: string; path: string; style: DisplayEntry['style'] }>();
  for (const model of models)
    for (const node of instances(model, ''))
      frames.set(`${model}\u0000${node.path}`, { model, path: node.path, style: { hidden: true } });
  const add = (objects: readonly RevisionObject[], frame: RevisionFrame) => {
    for (const object of objects) {
      const at = paths.get(object);
      if (!at) continue;
      for (const node of instances(at.model, at.path)) {
        if (node.part !== undefined)
          frames.set(`${at.model}\u0000${node.path}`, {
            model: at.model,
            path: node.path,
            style: {
              ...(frame.color !== undefined ? { color: frame.color } : {}),
              ...(frame.faceOpacity !== undefined ? { faceOpacity: frame.faceOpacity } : {}),
              ...(frame.edgeOpacity !== undefined ? { edgeOpacity: frame.edgeOpacity } : {}),
              ...(frame.visible === false ? { hidden: true } : {}),
            },
          });
      }
    }
  };
  if (suspended) frames.clear();
  else if (!shown) {
    frames.clear();
    const sources = new Set(stops.flatMap((stop) => stop.objects));
    for (const pair of pairs)
      for (const region of ['common', 'removed', 'added'] as const)
        add(
          pair[region].filter((object) => !sources.has(object)),
          { visible: false },
        );
  } else if (Number.isInteger(position)) add(stops[position].objects, { visible: true });
  else {
    const k = Math.floor(position);
    const pair = pairs[k];
    const at = transitionFrames(
      position - k,
      baseColor(stops[k].base),
      baseColor(stops[k + 1].base),
    );
    add(stops[k].objects, at.prior);
    add(stops[k + 1].objects, at.latter);
    for (const region of ['common', 'removed', 'added'] as const)
      if (regions[region]) add(pair[region], at[region]);
  }
  return [...frames.values()].map(({ model, path, style }) => ({
    target: target(model, path),
    style,
  }));
}

/** Whether a frame draws the surfaces of its occurrence. */
export function facesShown(frame?: RevisionFrame): boolean {
  return frame?.visible !== false && (frame?.faceOpacity ?? 1) > 0;
}

/** Whether a frame draws the edges of its occurrence. */
export function edgesShown(frame?: RevisionFrame): boolean {
  return frame?.visible !== false && (frame?.edgeOpacity ?? 1) > 0;
}

export function revisionState(stops: readonly RevisionStop[], position: number): RevisionState {
  const k = Math.floor(position);
  const u = position - k;
  return { position, from: stops[k].key, to: u ? stops[k + 1].key : stops[k].key, fraction: u };
}

export function mixColor(from: string, to: string, amount: number): string {
  return `#${[1, 3, 5]
    .map((at) =>
      Math.round(
        parseInt(from.slice(at, at + 2), 16) * (1 - amount) +
          parseInt(to.slice(at, at + 2), 16) * amount,
      )
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`;
}
