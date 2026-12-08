// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Picking uses the kernel's triangles and edges, without a renderer or a drawing context. Each
// body has a bounding volume hierarchy over its triangles and one over its edge segments, in its
// own frame, made when a pick first needs them (core/bvh.ts, golf_bvh's design). A pick moves its
// ray into each instance's frame and tests only the triangles and segments whose boxes it meets.

import { Bvh, rayEnters } from '../core/bvh.ts';
import type { CameraState } from '../core/camera.ts';
import { moved } from '../core/move.ts';
import { project } from '../core/projection.ts';
import type { Shape } from '../core/shapes.ts';
import type { BodyChanges, EdgeLine, FaceMesh } from '../kernel/mesh.ts';
import { pickProjected } from './pick-projected.ts';

export type Hit = {
  model: string;
  instance: string;
  /** A mark is a curve on a face that bounds nothing, drawn and picked as edges are. */
  kind: 'face' | 'edge' | 'mark' | 'vertex';
  id: string;
  point: Vec;
  depth: number;
};
export type PickInstance = {
  bodyToPart?: number[];
  path: string;
  matrix: number[];
  pickable?: boolean;
  drawn?: boolean;
  /** The move of the `position` and `rotation` styles, after the placement. */
  offset?: {
    position: [number, number, number];
    rotation: [number, number, number];
  };
};
export type PickBody = {
  model: string;
  points?: BodyChanges['points'];
  faces: Map<string, FaceMesh>;
  edges: Map<string, EdgeLine>;
  positions: Float32Array;
  indices: Uint32Array;
  triangleFace: string[];
  instances: Array<{ path: string; matrix: number[]; pickable: boolean; drawn: boolean }>;
  /** The hierarchy over the triangles, made when first needed. */
  faceTree?: Bvh;
  /** The hierarchy over the edge segments, and each segment's edge and first point. */
  edgeTree?: { bvh: Bvh; edges: EdgeLine[]; segments: Uint32Array };
};
export const PICK_RADIUS = 6;
type Vec = [number, number, number];
const add = (a: Vec, b: Vec): Vec => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a: Vec, b: Vec): Vec => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const mul = (a: Vec, t: number): Vec => [a[0] * t, a[1] * t, a[2] * t];
const dot = (a: Vec, b: Vec) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Vec, b: Vec): Vec => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const unit = (a: Vec): Vec => mul(a, 1 / (Math.hypot(...a) || 1));
const transform = (p: Vec, m: number[]): Vec => {
  const w = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
  return [
    (m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12]) / w,
    (m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13]) / w,
    (m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]) / w,
  ];
};

export class PickScene {
  readonly bodies = new Map<string, PickBody>();
  updateBody(changes: BodyChanges): void {
    const key = `${changes.model}\u0000${changes.body}`;
    let body = this.bodies.get(key);
    if (!body) {
      body = {
        model: changes.model,
        faces: new Map(),
        edges: new Map(),
        positions: new Float32Array(),
        indices: new Uint32Array(),
        triangleFace: [],
        instances: [],
      };
      this.bodies.set(key, body);
    }
    if (changes.whole || changes.points) body.points = changes.points;
    body.faceTree = undefined;
    body.edgeTree = undefined;
    if (changes.whole) {
      body.faces.clear();
      body.edges.clear();
    }
    for (const id of changes.removedFaces) body.faces.delete(id);
    for (const id of changes.removedEdges) body.edges.delete(id);
    for (const face of changes.faces) body.faces.set(face.id, face);
    for (const edge of changes.edges) body.edges.set(edge.id, edge);
    const faces = [...body.faces.values()];
    body.positions = new Float32Array(faces.reduce((n, f) => n + f.positions.length, 0));
    body.indices = new Uint32Array(faces.reduce((n, f) => n + f.triangles.length, 0));
    body.triangleFace = [];
    let p = 0,
      c = 0;
    for (const face of faces) {
      body.positions.set(face.positions, p);
      for (let i = 0; i < face.triangles.length; i++)
        body.indices[c + i] = face.triangles[i] + p / 3;
      for (let i = 0; i < face.triangles.length / 3; i++) body.triangleFace.push(face.id);
      p += face.positions.length;
      c += face.triangles.length;
    }
  }
  setInstances(model: string, body: string, instances: PickInstance[]): void {
    const entry = this.bodies.get(`${model}\u0000${body}`);
    if (entry)
      entry.instances = instances.map((i) => ({
        path: i.path,
        matrix:
          i.offset || i.bodyToPart
            ? [
                ...moved(
                  i.matrix,
                  i.offset?.position ?? [0, 0, 0],
                  i.offset?.rotation ?? [0, 0, 0],
                  i.bodyToPart,
                ),
              ]
            : [...i.matrix],
        pickable: i.pickable ?? true,
        drawn: i.drawn ?? true,
      }));
  }
  /** Whether the instance at `path` is drawn: neither hidden nor fully transparent. */
  isDrawn(model: string, path: string): boolean {
    for (const body of this.bodies.values())
      if (body.model === model)
        for (const instance of body.instances) if (instance.path === path) return instance.drawn;
    return false;
  }
  setPickable(model: string, path: string, pickable: boolean): void {
    for (const body of this.bodies.values())
      if (body.model === model)
        for (const instance of body.instances)
          if (instance.path === path) instance.pickable = pickable;
  }
  instance(model: string, path: string): { body: PickBody; matrix: number[] } | undefined {
    for (const body of this.bodies.values()) {
      if (body.model !== model) continue;
      const found = body.instances.find((i) => i.path === path);
      if (found) return { body, matrix: found.matrix };
    }
    return undefined;
  }
  removeBody(model: string, body: string): void {
    this.bodies.delete(`${model}\u0000${body}`);
  }
}

/** Hits both sides of every triangle, in world space, ordered by ray distance. */
export function pickRay(scene: PickScene, origin: Vec, direction: Vec): Hit[] {
  const ray = unit(direction),
    hits: Hit[] = [];
  for (const body of scene.bodies.values()) {
    // A body none of whose instances can be picked does not need its tree built.
    if (!body.instances.some((i) => i.pickable && i.drawn)) continue;
    const tree = faceTree(body);
    for (const instance of body.instances) {
      if (!instance.pickable || !instance.drawn) continue;
      const local = toLocal(instance.matrix, origin, ray);
      if (!local) continue;
      const at = (i: number): Vec =>
        transform(
          [body.positions[i * 3], body.positions[i * 3 + 1], body.positions[i * 3 + 2]],
          instance.matrix,
        );
      tree.visit(
        (box) => rayEnters(box, local.origin, local.direction) !== Infinity,
        (t) => {
          const a = at(body.indices[t * 3]),
            b = at(body.indices[t * 3 + 1]),
            c = at(body.indices[t * 3 + 2]);
          const ab = sub(b, a),
            ac = sub(c, a),
            normal = cross(ray, ac);
          const det = dot(ab, normal);
          if (Math.abs(det) < 1e-12) return;
          const ao = sub(origin, a),
            u = dot(ao, normal) / det;
          if (u < 0 || u > 1) return;
          const q = cross(ao, ab),
            v = dot(ray, q) / det;
          if (v < 0 || u + v > 1) return;
          const depth = dot(ac, q) / det;
          if (depth < 0) return;
          hits.push({
            model: body.model,
            instance: instance.path,
            kind: 'face',
            id: body.triangleFace[t],
            point: add(origin, mul(ray, depth)),
            depth,
          });
        },
      );
    }
  }
  return hits.sort((a, b) => a.depth - b.depth);
}

/** The body's triangle hierarchy, made the first time it is needed. */
export function faceTree(body: PickBody): Bvh {
  if (!body.faceTree) {
    const count = body.indices.length / 3;
    const boxes = new Float64Array(count * 6);
    for (let t = 0; t < count; t++) {
      boxes.fill(Infinity, t * 6, t * 6 + 3);
      boxes.fill(-Infinity, t * 6 + 3, t * 6 + 6);
      for (let j = 0; j < 3; j++) {
        const i = body.indices[t * 3 + j] * 3;
        for (let k = 0; k < 3; k++) {
          const x = body.positions[i + k];
          if (x < boxes[t * 6 + k]) boxes[t * 6 + k] = x;
          if (x > boxes[t * 6 + 3 + k]) boxes[t * 6 + 3 + k] = x;
        }
      }
    }
    body.faceTree = new Bvh(boxes);
  }
  return body.faceTree;
}

/** The body's edge segment hierarchy, made the first time it is needed. */
export function edgeTree(body: PickBody): NonNullable<PickBody['edgeTree']> {
  if (!body.edgeTree) {
    const edges = [
      ...body.edges.values(),
      ...(body.points ?? []).map((p) => ({ id: p.id, points: p.position, vertices: [p.id] })),
    ];
    const segments: number[] = [];
    const boxes: number[] = [];
    edges.forEach((edge, e) => {
      const pts = edge.points;
      // An edge of one point is one segment of no length, so that its ends are still found.
      const last = Math.max(pts.length - 6, 0);
      for (let i = 0; i <= last; i += 3) {
        const j = pts.length >= 6 ? i + 3 : i;
        segments.push(e, i);
        for (let k = 0; k < 3; k++) boxes.push(Math.min(pts[i + k], pts[j + k]));
        for (let k = 0; k < 3; k++) boxes.push(Math.max(pts[i + k], pts[j + k]));
      }
    });
    body.edgeTree = {
      bvh: new Bvh(new Float64Array(boxes)),
      edges,
      segments: new Uint32Array(segments),
    };
  }
  return body.edgeTree;
}

/**
 * A ray moved into the frame of an instance's `matrix`: `origin + t·direction` in the world is
 * `matrix` times `origin + t·direction` here, for the same `t`; with the least length the matrix
 * stretches a unit length to. `undefined` for a matrix that cannot be undone.
 */
function toLocal(
  m: number[],
  origin: Vec,
  direction: Vec,
): { origin: Vec; direction: Vec; scale: number } | undefined {
  const inverse = invert(m);
  if (!inverse) return undefined;
  const o = transform(origin, inverse);
  const d: Vec = [
    inverse[0] * direction[0] + inverse[4] * direction[1] + inverse[8] * direction[2],
    inverse[1] * direction[0] + inverse[5] * direction[1] + inverse[9] * direction[2],
    inverse[2] * direction[0] + inverse[6] * direction[1] + inverse[10] * direction[2],
  ];
  const scale = Math.min(
    Math.hypot(m[0], m[1], m[2]),
    Math.hypot(m[4], m[5], m[6]),
    Math.hypot(m[8], m[9], m[10]),
  );
  return { origin: o, direction: d, scale };
}

/** The inverse of an affine column-major matrix; `undefined` where it has none. */
function invert(m: number[]): number[] | undefined {
  const [a, b, c, , d, e, f, , g, h, i] = m;
  const det = a * (e * i - f * h) - d * (b * i - c * h) + g * (b * f - c * e);
  if (!Number.isFinite(det) || Math.abs(det) < 1e-300) return undefined;
  const r = [
    (e * i - f * h) / det,
    (c * h - b * i) / det,
    (b * f - c * e) / det,
    (f * g - d * i) / det,
    (a * i - c * g) / det,
    (c * d - a * f) / det,
    (d * h - e * g) / det,
    (b * g - a * h) / det,
    (a * e - b * d) / det,
  ];
  const [tx, ty, tz] = [m[12], m[13], m[14]];
  return [
    r[0],
    r[1],
    r[2],
    0,
    r[3],
    r[4],
    r[5],
    0,
    r[6],
    r[7],
    r[8],
    0,
    -(r[0] * tx + r[3] * ty + r[6] * tz),
    -(r[1] * tx + r[4] * ty + r[7] * tz),
    -(r[2] * tx + r[5] * ty + r[8] * tz),
    1,
  ];
}

/** The selected faces are drawn in front of the model. */
export function faceHighlights(
  scene: PickScene,
  faces: readonly { model: string; path: string; faceId: string }[],
  color: string,
): Shape[] {
  const shapes: Shape[] = [];
  for (const face of faces) {
    const instance = scene.instance(face.model, face.path);
    const mesh = instance?.body.faces.get(face.faceId);
    if (!mesh || !instance) continue;
    for (let i = 0; i < mesh.triangles.length; i += 3) {
      const points = [0, 1, 2].map((j) => {
        const index = mesh.triangles[i + j] * 3;
        return transform(
          [mesh.positions[index], mesh.positions[index + 1], mesh.positions[index + 2]],
          instance.matrix,
        );
      });
      shapes.push({
        type: 'polygon',
        points,
        style: { color, opacity: 0.38, depth: 'front', lit: false },
      });
    }
  }
  return shapes;
}

export type Rect = { left: number; top: number; width: number; height: number };
/** Face intersections and edge or endpoint hits within six CSS pixels of the cursor. */
export function pickAt(
  scene: PickScene,
  camera: CameraState,
  clientX: number,
  clientY: number,
  rect: Rect,
): Hit[] {
  if (camera.projection === 'perspective' || camera.viewOffset) {
    return pickProjected(scene, camera, clientX - rect.left, clientY - rect.top, rect);
  }
  const dir = unit([...camera.direction]),
    up = unit([...camera.up]),
    right = unit(cross(dir, up));
  const target: Vec = [...camera.target];
  const mmPerPx = camera.height / rect.height;
  const sx = clientX - (rect.left + rect.width / 2),
    sy = rect.top + rect.height / 2 - clientY;
  const through = add(add(target, mul(right, sx * mmPerPx)), mul(up, sy * mmPerPx));
  const depthOf = (p: Vec) => dot(sub(p, target), dir);
  const reach = 1e5;
  const hits = pickRay(scene, add(through, mul(dir, -reach)), dir).map((h) => ({
    ...h,
    depth: h.depth - reach,
  }));
  const screen = (p: Vec): [number, number] => [
    dot(sub(p, through), right) / mmPerPx,
    dot(sub(p, through), up) / mmPerPx,
  ];
  // The segments that can be within the pick radius: their boxes, grown by it, meet the line
  // through the cursor. The view is orthographic, so a distance across the screen is one across
  // the line.
  const radius = PICK_RADIUS * mmPerPx * 1.01;
  for (const body of scene.bodies.values()) {
    // A body none of whose instances can be picked does not need its tree built.
    if (!body.instances.some((i) => i.pickable && i.drawn)) continue;
    const tree = edgeTree(body);
    for (const instance of body.instances) {
      if (!instance.pickable || !instance.drawn) continue;
      const local = toLocal(instance.matrix, add(through, mul(dir, -1e9)), dir);
      if (!local) continue;
      const near = new Map<number, number[]>();
      tree.bvh.visit(
        (box) => rayEnters(box, local.origin, local.direction, radius / local.scale) !== Infinity,
        (s) => {
          const e = tree.segments[s * 2];
          const list = near.get(e) ?? [];
          list.push(tree.segments[s * 2 + 1]);
          near.set(e, list);
        },
      );
      for (const [e, starts] of [...near].sort((a, b) => a[0] - b[0])) {
        const edge = tree.edges[e];
        const pts = edge.points;
        let best: { distance: number; point: Vec } | undefined;
        for (const i of starts.sort((a, b) => a - b)) {
          if (i + 5 >= pts.length) continue;
          const a = transform([pts[i], pts[i + 1], pts[i + 2]], instance.matrix);
          const b = transform([pts[i + 3], pts[i + 4], pts[i + 5]], instance.matrix);
          const [ax, ay] = screen(a),
            [bx, by] = screen(b);
          const lx = bx - ax,
            ly = by - ay,
            length = lx * lx + ly * ly;
          const t = length > 0 ? Math.min(1, Math.max(0, -(ax * lx + ay * ly) / length)) : 0;
          const distance = Math.hypot(ax + lx * t, ay + ly * t);
          if (distance <= PICK_RADIUS && (!best || distance < best.distance))
            best = { distance, point: add(a, mul(sub(b, a), t)) };
        }
        if (best)
          hits.push({
            model: body.model,
            instance: instance.path,
            kind: edge.face ? 'mark' : 'edge',
            id: edge.id,
            point: best.point,
            depth: depthOf(best.point),
          });
        const ends = [
          [edge.vertices[0], 0],
          [edge.vertices[edge.vertices.length - 1], pts.length - 3],
        ] as const;
        for (const [id, at] of ends) {
          if (id === undefined) continue;
          const p = transform([pts[at], pts[at + 1], pts[at + 2]], instance.matrix),
            [x, y] = screen(p);
          const seen = hits.some(
            (h) =>
              h.kind === 'vertex' &&
              h.id === id &&
              h.instance === instance.path &&
              h.model === body.model,
          );
          if (!seen && Math.hypot(x, y) <= PICK_RADIUS)
            hits.push({
              model: body.model,
              instance: instance.path,
              kind: 'vertex',
              id,
              point: p,
              depth: depthOf(p),
            });
        }
      }
    }
  }
  return hits.sort((a, b) => a.depth - b.depth);
}

/** A box on the canvas, in CSS pixels from its top left corner. */
export type ScreenBox = { left: number; top: number; right: number; bottom: number };
/** A face of an instance. */
export type BoxFace = { model: string; instance: string; id: string };

/**
 * The faces of drawn, pickable instances that are fully inside `box`, hidden ones included. A
 * face is inside when every point of its mesh projects into the box. `keep` leaves out the points
 * a section cuts away: a face counts by the points left, and not at all when none are left. In a
 * perspective view a face with a point at or behind the eye is not inside.
 */
export function facesInBox(
  scene: PickScene,
  camera: CameraState,
  box: ScreenBox,
  rect: Rect,
  keep: (model: string, point: Vec) => boolean = () => true,
): BoxFace[] {
  const size = { width: rect.width, height: rect.height };
  const found: BoxFace[] = [];
  for (const body of scene.bodies.values()) {
    for (const instance of body.instances) {
      if (!instance.pickable || !instance.drawn) continue;
      for (const face of body.faces.values()) {
        const p = face.positions;
        let kept = 0;
        let inside = p.length > 0;
        for (let i = 0; inside && i < p.length; i += 3) {
          const point = transform([p[i], p[i + 1], p[i + 2]], instance.matrix);
          if (!keep(body.model, point)) continue;
          kept += 1;
          const at = project(camera, size, point);
          inside =
            (camera.projection !== 'perspective' || at.depth > 0) &&
            at.x >= box.left &&
            at.x <= box.right &&
            at.y >= box.top &&
            at.y <= box.bottom;
        }
        if (inside && kept > 0)
          found.push({ model: body.model, instance: instance.path, id: face.id });
      }
    }
  }
  return found;
}
