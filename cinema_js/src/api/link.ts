// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { type CameraState, cameraState } from '../core/camera.ts';
import { invalid } from '../core/errors.ts';
import { relativeOrientation } from '../core/link-rotation.ts';
import type { Viewer } from './viewer.ts';

/** Channels shared by linked viewers; omitted channels default to on. */
export type LinkOptions = { rotate?: boolean; pan?: boolean; zoom?: boolean };

type Edge = {
  a: Viewer;
  b: Viewer;
  startA: CameraState;
  startB: CameraState;
  options: LinkOptions;
};
const edges = new Map<Viewer, Set<Edge>>();
const listeners = new Map<Viewer, () => void>();
let propagating = false;
const full = (options: LinkOptions) =>
  options.rotate !== false && options.pan !== false && options.zoom !== false;

/** Preserve the receiver's lens when synchronising a linked perspective camera's zoom. */
const distanceForHeight = (height: number, fov: number) =>
  height / (2 * Math.tan((fov * Math.PI) / 360));

function remove(edge: Edge): void {
  for (const viewer of [edge.a, edge.b]) {
    const linked = edges.get(viewer);
    linked?.delete(edge);
    if (linked?.size === 0) {
      edges.delete(viewer);
      listeners.get(viewer)?.();
      listeners.delete(viewer);
    }
  }
}

/** Remove every link involving a viewer before its event source is disposed. */
export function unlinkViewer(viewer: Viewer): void {
  for (const edge of [...(edges.get(viewer) ?? [])]) remove(edge);
}

function changed(source: Viewer): void {
  if (propagating) return;
  propagating = true;
  try {
    const visited = new Set<Viewer>([source]);
    const queue = [source];
    for (let i = 0; i < queue.length; i++) {
      const from = queue[i];
      for (const edge of edges.get(from) ?? []) {
        if (
          edge.options.rotate === false &&
          edge.options.pan === false &&
          edge.options.zoom === false
        )
          continue;
        const to = edge.a === from ? edge.b : edge.a;
        if (visited.has(to)) continue;
        visited.add(to);
        queue.push(to);
        const state = cameraState(from.camera);
        const own = cameraState(to.camera);
        const startFrom = edge.a === from ? edge.startA : edge.startB;
        const startTo = edge.a === from ? edge.startB : edge.startA;
        const orientation = full(edge.options)
          ? { direction: state.direction, up: state.up }
          : edge.options.rotate === false
            ? { direction: own.direction, up: own.up }
            : relativeOrientation(state, startFrom, startTo);
        const next: CameraState = {
          ...own,
          ...orientation,
          target: edge.options.pan === false ? own.target : state.target,
          height: edge.options.zoom === false ? own.height : state.height,
          ...(own.projection === 'perspective'
            ? {
                distance: distanceForHeight(
                  edge.options.zoom === false ? own.height : state.height,
                  own.fov as number,
                ),
              }
            : {}),
        };
        const fitHeight = full(edge.options) ? from.camera.zoom * state.height : undefined;
        if (
          own.height !== next.height ||
          own.distance !== next.distance ||
          (fitHeight !== undefined && to.camera.zoom !== from.camera.zoom) ||
          !(['direction', 'up', 'target'] as const).every((key) =>
            own[key].every((value, index) => value === next[key][index]),
          )
        )
          to.receiveLinkedCamera(() => {
            to.camera.setState(next, fitHeight);
          }, source.isAutomaticFit);
      }
    }
  } finally {
    propagating = false;
  }
}

/** Link a group in both directions. The first viewer supplies enabled pan/zoom channels at link time. */
export function link(viewers: readonly Viewer[], options: LinkOptions = {}): () => void {
  if (!Array.isArray(viewers) || viewers.length < 2)
    throw invalid('link.viewers', 'needs at least two viewers');
  for (const viewer of viewers) {
    if (!viewer || typeof viewer.assertActive !== 'function')
      throw invalid('link.viewers', 'needs viewers');
    viewer.assertActive();
  }
  if (!options || typeof options !== 'object' || Array.isArray(options))
    throw invalid('link.options', 'needs channel options');
  for (const key of ['rotate', 'pan', 'zoom'] as const) {
    if (options[key] !== undefined && typeof options[key] !== 'boolean')
      throw invalid(`link.${key}`, 'needs a Boolean');
  }
  if (options.rotate === false && options.pan === false && options.zoom === false)
    throw invalid('link.options', 'needs at least one enabled channel');
  if (new Set(viewers).size !== viewers.length)
    throw invalid('link.viewers', 'a viewer can occur only once');
  // The link's channels are fixed at creation even if the caller later edits its options object.
  options = { ...options };
  const first = viewers[0];
  // Initial synchronisation is not a camera change from the group's point of view.
  const wasPropagating = propagating;
  propagating = true;
  try {
    const state = cameraState(first.camera);
    for (const viewer of viewers.slice(1)) {
      if (!full(options) && options.pan === false && options.zoom === false) continue;
      const own = cameraState(viewer.camera);
      viewer.camera.setState(
        {
          ...own,
          direction: full(options) ? state.direction : own.direction,
          up: full(options) ? state.up : own.up,
          target: options.pan === false ? own.target : state.target,
          height: options.zoom === false ? own.height : state.height,
          ...(own.projection === 'perspective'
            ? {
                distance: distanceForHeight(
                  options.zoom === false ? own.height : state.height,
                  own.fov as number,
                ),
              }
            : {}),
        },
        full(options) ? first.camera.zoom * state.height : undefined,
      );
    }
  } finally {
    propagating = wasPropagating;
  }
  const added: Edge[] = [];
  for (const viewer of viewers.slice(1)) {
    const edge: Edge = {
      a: first,
      b: viewer,
      startA: cameraState(first.camera),
      startB: cameraState(viewer.camera),
      options,
    };
    added.push(edge);
    for (const member of [first, viewer]) {
      if (!edges.has(member)) {
        edges.set(member, new Set());
        listeners.set(
          member,
          member.on('camerachange', () => changed(member)),
        );
      }
      edges.get(member)?.add(edge);
    }
  }
  return () => {
    for (const edge of added) remove(edge);
  };
}
