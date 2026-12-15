// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Where a section plane cuts a body's triangles: a segment across each triangle that has corners on
// both sides of the plane. Drawn as the outline of the section's cap, with the CAD edge shader.

import { Matrix4, type Plane } from 'three';

/** A body's triangles, in its own frame. */
export type Triangles = {
  /** x, y, z for each vertex. */
  positions: ArrayLike<number>;
  /** Three vertex indices a triangle. Unused triangles have three equal indices and are skipped. */
  index: ArrayLike<number>;
  /** The face of each vertex. */
  faceIndex?: ArrayLike<number>;
};

/** Segments as start and end points, each `x, y, z`, in world space. */
export type Segments = { starts: number[]; ends: number[] };

/**
 * Adds to `out` the segments where `plane` (world) cuts `body` placed by `matrix`, for the faces
 * `drawn` accepts. Each point moves `lift` mm along the plane's normal, to the side the section
 * keeps, so it draws over the cap and not under it.
 */
export function cut(
  body: Triangles,
  matrix: Matrix4,
  plane: Plane,
  out: Segments,
  drawn: (face: number) => boolean = () => true,
  lift = 1e-3,
): void {
  // The plane in the body's frame, so only the cut points need placing.
  const local = plane.clone().applyMatrix4(new Matrix4().copy(matrix).invert());
  const { x: nx, y: ny, z: nz } = local.normal;
  const c = local.constant;
  const p = body.positions;
  const e = matrix.elements;
  const [lx, ly, lz] = [plane.normal.x * lift, plane.normal.y * lift, plane.normal.z * lift];
  const ends: number[] = [];
  const place = (x: number, y: number, z: number, into: number[]) => {
    into.push(
      e[0] * x + e[4] * y + e[8] * z + e[12] + lx,
      e[1] * x + e[5] * y + e[9] * z + e[13] + ly,
      e[2] * x + e[6] * y + e[10] * z + e[14] + lz,
    );
  };
  const distance = (v: number) => nx * p[v * 3] + ny * p[v * 3 + 1] + nz * p[v * 3 + 2] + c;
  const triangles = Math.floor(body.index.length / 3);
  for (let t = 0; t < triangles; t += 1) {
    const a = body.index[t * 3];
    const b = body.index[t * 3 + 1];
    const v = body.index[t * 3 + 2];
    if (a === b && b === v) continue;
    const d = [distance(a), distance(b), distance(v)];
    // Most triangles are wholly on one side of the plane and add nothing: they are passed over
    // before the face's style is looked up.
    if ((d[0] > 0 && d[1] > 0 && d[2] > 0) || (d[0] < 0 && d[1] < 0 && d[2] < 0)) continue;
    if (body.faceIndex && !drawn(body.faceIndex[a])) continue;
    const corners = [a, b, v];
    ends.length = 0;
    // A triangle with an edge in the plane: that edge, unless the whole triangle is in it.
    const on = [0, 1, 2].filter((k) => d[k] === 0);
    if (on.length === 2) {
      for (const k of on)
        place(p[corners[k] * 3], p[corners[k] * 3 + 1], p[corners[k] * 3 + 2], ends);
      out.starts.push(ends[0], ends[1], ends[2]);
      out.ends.push(ends[3], ends[4], ends[5]);
      continue;
    }
    for (let k = 0; k < 3; k += 1) {
      const i = corners[k];
      const j = corners[(k + 1) % 3];
      const di = d[k];
      const dj = d[(k + 1) % 3];
      // An edge that crosses the plane, or ends on it (counted at its start only, once).
      if ((di < 0 && dj > 0) || (di > 0 && dj < 0) || (di === 0 && dj !== 0)) {
        const s = di === 0 ? 0 : di / (di - dj);
        place(
          p[i * 3] + (p[j * 3] - p[i * 3]) * s,
          p[i * 3 + 1] + (p[j * 3 + 1] - p[i * 3 + 1]) * s,
          p[i * 3 + 2] + (p[j * 3 + 2] - p[i * 3 + 2]) * s,
          ends,
        );
      }
    }
    if (ends.length === 6) {
      out.starts.push(ends[0], ends[1], ends[2]);
      out.ends.push(ends[3], ends[4], ends[5]);
    }
  }
}
