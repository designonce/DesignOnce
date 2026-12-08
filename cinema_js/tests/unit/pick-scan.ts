// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Picking by testing every triangle and edge segment, as render/pick.ts did before it used a
// bounding volume hierarchy: the tests compare the two.

import type { CameraState } from '../../src/core/camera.ts';
import { type Hit, PICK_RADIUS, type PickScene, type Rect } from '../../src/render/pick.ts';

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

/** Hits both sides of every triangle, in world space, ordered by ray distance. */
export function scanRay(scene: PickScene, origin: Vec, direction: Vec): Hit[] {
  const ray = unit(direction),
    hits: Hit[] = [];
  for (const body of scene.bodies.values())
    for (const instance of body.instances) {
      if (!instance.pickable) continue;
      const at = (i: number): Vec =>
        transform(
          [body.positions[i * 3], body.positions[i * 3 + 1], body.positions[i * 3 + 2]],
          instance.matrix,
        );
      for (let t = 0; t < body.triangleFace.length; t++) {
        const a = at(body.indices[t * 3]),
          b = at(body.indices[t * 3 + 1]),
          c = at(body.indices[t * 3 + 2]);
        const ab = sub(b, a),
          ac = sub(c, a),
          normal = cross(ray, ac);
        const det = dot(ab, normal);
        if (Math.abs(det) < 1e-12) continue;
        const ao = sub(origin, a),
          u = dot(ao, normal) / det;
        if (u < 0 || u > 1) continue;
        const q = cross(ao, ab),
          v = dot(ray, q) / det;
        if (v < 0 || u + v > 1) continue;
        const depth = dot(ac, q) / det;
        if (depth < 0) continue;
        hits.push({
          model: body.model,
          instance: instance.path,
          kind: 'face',
          id: body.triangleFace[t],
          point: add(origin, mul(ray, depth)),
          depth,
        });
      }
    }
  return hits.sort((a, b) => a.depth - b.depth);
}

/** Face intersections and edge or endpoint hits within six CSS pixels of the cursor. */
export function scanAt(
  scene: PickScene,
  camera: CameraState,
  clientX: number,
  clientY: number,
  rect: Rect,
): Hit[] {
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
  const hits = scanRay(scene, add(through, mul(dir, -reach)), dir).map((h) => ({
    ...h,
    depth: h.depth - reach,
  }));
  const screen = (p: Vec): [number, number] => [
    dot(sub(p, through), right) / mmPerPx,
    dot(sub(p, through), up) / mmPerPx,
  ];
  for (const body of scene.bodies.values())
    for (const instance of body.instances) {
      if (!instance.pickable) continue;
      for (const edge of body.edges.values()) {
        const pts = edge.points;
        let best: { distance: number; point: Vec } | undefined;
        for (let i = 0; i + 5 < pts.length; i += 3) {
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
            (h) => h.kind === 'vertex' && h.id === id && h.instance === instance.path,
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
  return hits.sort((a, b) => a.depth - b.depth);
}
