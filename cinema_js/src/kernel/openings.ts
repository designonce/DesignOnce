// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** The endpoints of open triangle sides, in the body's frame, each point once. */
export function openingPoints(points: ArrayLike<number>, edges: Iterable<number>): Float32Array {
  const ids = new Set(edges);
  const out = new Float32Array(ids.size * 3);
  let i = 0;
  for (const id of ids) {
    out.set([points[id * 3], points[id * 3 + 1], points[id * 3 + 2]], i);
    i += 3;
  }
  return out;
}

/** Find open sides across face meshes, joining their copies of the same position. */
export function meshOpenings(
  faces: readonly { positions: Float32Array; triangles: Uint32Array }[],
): Float32Array {
  const ids = new Map<string, number>();
  const points: number[] = [];
  const sides = new Map<string, { a: number; b: number; count: number }>();
  for (const { positions, triangles } of faces) {
    const local: number[] = [];
    for (let i = 0; i < positions.length; i += 3) {
      const p = [positions[i], positions[i + 1], positions[i + 2]];
      const key = p.join(',');
      let id = ids.get(key);
      if (id === undefined) {
        id = ids.size;
        ids.set(key, id);
        points.push(...p);
      }
      local.push(id);
    }
    for (let t = 0; t < triangles.length; t += 3) {
      for (let c = 0; c < 3; c++) {
        const from = local[triangles[t + c]];
        const to = local[triangles[t + ((c + 1) % 3)]];
        if (from === to) continue;
        const a = Math.min(from, to);
        const b = Math.max(from, to);
        const key = `${a},${b}`;
        const side = sides.get(key) ?? { a, b, count: 0 };
        side.count += from < to ? 1 : -1;
        sides.set(key, side);
      }
    }
  }
  // As in golf's Mesh.open_edges(), opposite triangle sides cancel.
  return openingPoints(
    points,
    [...sides.values()].filter((side) => side.count !== 0).flatMap(({ a, b }) => [a, b]),
  );
}
