// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Perspective edge and endpoint picking uses projected pixel distances. An edge crossing the eye
// is clipped in front of it; no fixed world-space BVH padding is valid at every depth.
import type { CameraState } from '../core/camera.ts';
import { pixelRay, project } from '../core/projection.ts';
import { edgeTree, type Hit, PICK_RADIUS, type PickScene, pickRay, type Rect } from './pick.ts';

type Vec = [number, number, number];
const world = (p: ArrayLike<number>, i: number, m: number[]): Vec => [
  m[0] * p[i] + m[4] * p[i + 1] + m[8] * p[i + 2] + m[12],
  m[1] * p[i] + m[5] * p[i + 1] + m[9] * p[i + 2] + m[13],
  m[2] * p[i] + m[6] * p[i + 1] + m[10] * p[i + 2] + m[14],
];
const mix = (a: Vec, b: Vec, t: number): Vec => a.map((v, i) => v + (b[i] - v) * t) as Vec;

export function pickProjected(
  scene: PickScene,
  camera: CameraState,
  x: number,
  y: number,
  rect: Rect,
  tolerance = PICK_RADIUS,
): Hit[] {
  const size = { width: rect.width, height: rect.height };
  const ray = pixelRay(camera, size, x, y);
  // Orthographic offset views still need to start behind the scene, like the original pickAt.
  const eye: Vec =
    camera.projection === 'perspective'
      ? ray.origin
      : (ray.origin.map((v, i) => v - ray.direction[i] * 1e5) as Vec);
  const hits = pickRay(scene, eye, ray.direction);
  if (tolerance < 0) return hits;
  const seenVertices = new Set<string>();
  const range = (p: Vec) => Math.hypot(...p.map((v, i) => v - eye[i]));
  for (const body of scene.bodies.values()) {
    if (!body.instances.some((instance) => instance.pickable && instance.drawn)) continue;
    const tree = edgeTree(body);
    for (const instance of body.instances) {
      if (!instance.pickable || !instance.drawn) continue;
      const candidates = new Map<number, number[]>();
      tree.bvh.visit(
        (box) => {
          let minX = Infinity,
            maxX = -Infinity,
            minY = Infinity,
            maxY = -Infinity;
          for (let corner = 0; corner < 8; corner++) {
            const local: Vec = [
              box[corner & 1 ? 3 : 0],
              box[corner & 2 ? 4 : 1],
              box[corner & 4 ? 5 : 2],
            ];
            const p = project(camera, size, world(local, 0, instance.matrix));
            // A box crossing the eye can project to infinity. Visit it rather than lose an edge.
            if (
              !Number.isFinite(p.x + p.y) ||
              (camera.projection === 'perspective' && p.depth <= 0)
            )
              return true;
            minX = Math.min(minX, p.x);
            maxX = Math.max(maxX, p.x);
            minY = Math.min(minY, p.y);
            maxY = Math.max(maxY, p.y);
          }
          return (
            x >= minX - tolerance &&
            x <= maxX + tolerance &&
            y >= minY - tolerance &&
            y <= maxY + tolerance
          );
        },
        (s) => {
          const index = tree.segments[s * 2];
          const starts = candidates.get(index) ?? [];
          starts.push(tree.segments[s * 2 + 1]);
          candidates.set(index, starts);
        },
      );
      for (const [index, starts] of [...candidates].sort((a, b) => a[0] - b[0])) {
        const edge = tree.edges[index];
        let best: { distance: number; point: Vec } | undefined;
        const pts = edge.points;
        for (const i of starts.sort((a, b) => a - b)) {
          if (i + 5 >= pts.length) continue;
          let a = world(pts, i, instance.matrix);
          let b = world(pts, i + 3, instance.matrix);
          let pa = project(camera, size, a);
          let pb = project(camera, size, b);
          if (camera.projection === 'perspective') {
            if (pa.depth <= 0 && pb.depth <= 0) continue;
            // Avoid projecting the endpoint at the eye or behind it.
            if (pa.depth <= 0) {
              a = mix(a, b, (0.001 - pa.depth) / (pb.depth - pa.depth));
              pa = project(camera, size, a);
            } else if (pb.depth <= 0) {
              b = mix(a, b, (pa.depth - 0.001) / (pa.depth - pb.depth));
              pb = project(camera, size, b);
            }
          }
          const dx = pb.x - pa.x,
            dy = pb.y - pa.y;
          const length = dx * dx + dy * dy;
          const t = length
            ? Math.max(0, Math.min(1, ((x - pa.x) * dx + (y - pa.y) * dy) / length))
            : 0;
          const distance = Math.hypot(pa.x + t * dx - x, pa.y + t * dy - y);
          if (distance <= tolerance && (!best || distance < best.distance)) {
            const u =
              camera.projection === 'perspective'
                ? (t * pa.depth) / ((1 - t) * pb.depth + t * pa.depth)
                : t;
            best = { distance, point: mix(a, b, u) };
          }
        }
        if (best)
          hits.push({
            model: body.model,
            instance: instance.path,
            kind: edge.face ? 'mark' : 'edge',
            id: edge.record ?? edge.id,
            point: best.point,
            depth: range(best.point),
          });
        for (const [id, i] of [
          [edge.vertices[0], 0],
          [edge.vertices.at(-1), pts.length - 3],
        ] as const) {
          if (!id || i < 0) continue;
          const point = world(pts, i, instance.matrix);
          const p = project(camera, size, point);
          if (p.depth <= 0 && camera.projection === 'perspective') continue;
          if (Math.hypot(p.x - x, p.y - y) <= tolerance) {
            const key = `${body.model}\u0000${instance.path}\u0000${id}`;
            if (seenVertices.has(key)) continue;
            seenVertices.add(key);
            hits.push({
              model: body.model,
              instance: instance.path,
              kind: 'vertex',
              id,
              point,
              depth: range(point),
            });
          }
        }
      }
    }
  }
  return hits.sort((a, b) => a.depth - b.depth);
}
