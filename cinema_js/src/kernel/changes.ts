// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Live edits retain unchanged versioned record keys within one accepted body stream.
// A fork has a different stream slot even when its raw record keys match.

import { type TransferThread, threadLines, threadShades } from '../transfer/read.ts';
import {
  type BodyScope,
  edgesOf,
  facesOf,
  type GolfPart,
  type LocalBody,
  recordId,
  verticesOf,
} from './golf-types.ts';
import { type BodyChanges, meshByFace, sampleEdges } from './mesh.ts';

/** What changed between the part shown before and the part shown now. */
export type FaceChanges =
  | { whole: true }
  | { whole: false; faces: Set<string>; edges: Set<string>; removed: Set<string> };

/**
 * The faces and edges to send again. The same part shown again changes nothing. A part made from
 * the previous one in the same stream keeps unchanged versioned face keys; the others, and the
 * faces next to them, change. A rigid move keeps local mesh records. A fork needs a new mesh.
 */
export function changedFaces(
  previous: GolfPart | undefined,
  next: GolfPart,
  sharedStream = false,
  beforeScope?: BodyScope,
  nextScope?: BodyScope,
): FaceChanges {
  if (
    previous &&
    previous.revision_id() === next.revision_id() &&
    previous.name() === next.name()
  ) {
    return { whole: false, faces: new Set(), edges: new Set(), removed: new Set() };
  }
  if (!previous) {
    return { whole: true };
  }
  if (
    (!sharedStream && previous.part_stream() !== next.part_stream()) ||
    previous.name() !== next.name() ||
    JSON.stringify(previous.colour()) !== JSON.stringify(next.colour())
  ) {
    return { whole: true };
  }
  const before = new Map(facesOf(previous, beforeScope).map((f) => [recordId(f), f]));
  const after = facesOf(next, nextScope);
  const changed = after.filter((f) => !before.has(recordId(f)));
  if (after.length > 0 && changed.length === after.length) {
    return { whole: true };
  }
  const ids = new Set(after.map((f) => recordId(f)));
  const faces = new Set(
    after
      .filter((face) => {
        const old = before.get(recordId(face));
        return old && JSON.stringify(old.colour(previous)) !== JSON.stringify(face.colour(next));
      })
      .map((face) => recordId(face)),
  );
  const edges = new Set<string>();
  for (const face of changed) {
    faces.add(recordId(face));
    for (const edge of face.edges(next).to_array()) {
      edges.add(recordId(edge));
      for (const neighbour of edge.faces(next).to_array()) {
        faces.add(recordId(neighbour));
      }
    }
  }
  const removed = new Set([...before.keys()].filter((id) => !ids.has(id)));
  return { whole: false, faces, edges, removed };
}

/**
 * The change message of one body, or `null` when nothing changed. `nextRow` is the viewer row that
 * `next` belongs to, where it is one, and `beforeThreads` are the threads the row had before. A
 * thread is drawn as its faces' shading and the circles at its ends.
 */
export function bodyChanges(
  model: string,
  body: string,
  previous: GolfPart | undefined,
  next: GolfPart,
  chord: number,
  angle: number,
  sharedStream = false,
  beforeScope?: BodyScope,
  nextRow?: Pick<LocalBody, 'scope' | 'owner' | 'threads'>,
  beforeThreads: TransferThread[] = [],
): BodyChanges | null {
  const nextScope = nextRow?.scope;
  const change = changedFaces(previous, next, sharedStream, beforeScope, nextScope);
  // A row keeps its display part while its faces do, so a thread added alone changes only `threads`.
  const threads = nextRow?.threads ?? [];
  const sameThreads = JSON.stringify(threads) === JSON.stringify(beforeThreads);
  if (
    previous?.revision_id() === next.revision_id() &&
    previous.name() === next.name() &&
    sameThreads
  )
    return null;
  const isolated = (part: GolfPart, scope?: BodyScope) =>
    verticesOf(part, scope)
      .filter((v) => v.edges(part).to_array().length === 0)
      .map((v) => ({ id: recordId(v), position: new Float32Array(v.point(part)) }));
  const points = isolated(next, nextScope);
  const only = change.whole ? undefined : change.faces;
  const nextEdges = new Set(edgesOf(next, nextScope).map((e) => recordId(e)));
  const removedEdges =
    previous && !change.whole
      ? edgesOf(previous, beforeScope)
          .map((e) => recordId(e))
          .filter((id) => !nextEdges.has(id))
      : [];
  const circles = threadLines(threads, []);
  if (!change.whole) {
    const kept = new Set(circles.map((line) => line.id));
    for (const line of threadLines(beforeThreads, []))
      if (!kept.has(line.id)) removedEdges.push(line.id);
  }
  const free = edgesOf(next, nextScope).filter((e) => !e.faces(next).to_array().length);
  if (!change.whole && previous) {
    const old = new Set(edgesOf(previous, beforeScope).map((e) => recordId(e)));
    for (const e of free) if (!old.has(recordId(e))) change.edges.add(recordId(e));
    if (
      !change.faces.size &&
      !change.edges.size &&
      !change.removed.size &&
      !removedEdges.length &&
      sameThreads &&
      JSON.stringify(points) === JSON.stringify(isolated(previous, beforeScope))
    )
      return null;
  }
  const mesh = meshByFace(next, chord, angle, only, nextRow);
  const edges = sampleEdges(next, chord, change.whole ? undefined : change.edges, angle, nextScope);
  if (change.whole || !sameThreads) edges.push(...circles);
  // Include retained wires, too, when a change sends only a subset of the edges.
  const freeIds = new Set(free.map((e) => recordId(e)));
  for (const edge of edges) if (freeIds.has(edge.id)) edge.free = true;
  const lines = change.whole ? edges : sampleEdges(next, chord, freeIds, angle, nextScope);
  for (const coords of [
    ...points.map((p) => p.position),
    ...lines.filter((e) => freeIds.has(e.id)).map((e) => e.points),
  ]) {
    for (let i = 0; i < coords.length; i++) {
      const axis = i % 3;
      mesh.bounds.min[axis] = Math.min(mesh.bounds.min[axis], coords[i]);
      mesh.bounds.max[axis] = Math.max(mesh.bounds.max[axis], coords[i]);
    }
  }
  return {
    model,
    body,
    whole: change.whole,
    faces: mesh.faces,
    removedFaces: change.whole ? [] : [...change.removed],
    edges,
    removedEdges,
    bounds: mesh.bounds,
    points,
    threads: threadShades(threads, []),
    closed: (nextScope?.faces.length ?? next.num_faces()) > 0 && mesh.closed,
    warnings: mesh.warnings,
  };
}
