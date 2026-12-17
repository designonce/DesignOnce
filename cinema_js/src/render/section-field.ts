// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** One instance's cut segments in plane coordinates: x1, y1, x2, y2. */
export type PlaneCut = {
  segments: Array<readonly [number, number, number, number]>;
  fill: boolean;
};

export type SectionField = {
  /** Distance divided by falloff, clamped to 1 and encoded as a byte. */
  data: Uint8Array;
  resolution: number;
  min: [number, number];
  size: number;
};

/** Rasterizes the union of the cuts, then measures distance with two eight-neighbour passes. */
export function sectionField(
  cuts: readonly PlaneCut[],
  falloff: number,
  resolution = 192,
): SectionField | null {
  let minX = Infinity,
    minY = Infinity,
    maxX = -Infinity,
    maxY = -Infinity;
  for (const { segments } of cuts) {
    for (const [ax, ay, bx, by] of segments) {
      minX = Math.min(minX, ax, bx);
      minY = Math.min(minY, ay, by);
      maxX = Math.max(maxX, ax, bx);
      maxY = Math.max(maxY, ay, by);
    }
  }
  if (!Number.isFinite(minX)) return null;
  // Two clear texels beyond the falloff keep linear filtering transparent at the quad's edge.
  const size = (Math.max(maxX - minX, maxY - minY) + 2 * falloff) / (1 - 4 / resolution);
  const step = size / resolution;
  const min: [number, number] = [(minX + maxX - size) / 2, (minY + maxY - size) / 2];
  const distance = new Float32Array(resolution * resolution).fill(falloff);
  for (const { segments, fill } of cuts) {
    const rows: number[][] = Array.from({ length: resolution }, () => []);
    const seen = new Set<string>();
    for (const [ax, ay, bx, by] of segments) {
      const x1 = (ax - min[0]) / step - 0.5,
        y1 = (ay - min[1]) / step - 0.5;
      const x2 = (bx - min[0]) / step - 0.5,
        y2 = (by - min[1]) / step - 0.5;
      // A cut exactly along a shared triangle edge can contribute that segment twice.
      const a = `${Math.round(x1 * 1e6)},${Math.round(y1 * 1e6)}`;
      const b = `${Math.round(x2 * 1e6)},${Math.round(y2 * 1e6)}`;
      const key = a < b ? `${a}:${b}` : `${b}:${a}`;
      if (seen.has(key)) continue;
      seen.add(key);
      // Include open cuts as well as closed regions. Half-texel steps leave no gaps in the line.
      const count = Math.max(1, Math.ceil(Math.max(Math.abs(x2 - x1), Math.abs(y2 - y1)) * 2));
      for (let i = 0; i <= count; i++) {
        const x = Math.round(x1 + ((x2 - x1) * i) / count);
        const y = Math.round(y1 + ((y2 - y1) * i) / count);
        distance[y * resolution + x] = 0;
      }
      if (!fill || y1 === y2) continue;
      // Half-open intervals count a shared vertex once. Fill each instance separately, so
      // overlapping parts form a union rather than cancelling each other with even-odd fill.
      for (let y = Math.ceil(Math.min(y1, y2)); y < Math.max(y1, y2); y++)
        rows[y].push(x1 + ((x2 - x1) * (y - y1)) / (y2 - y1));
    }
    for (let y = 0; y < resolution; y++) {
      const row = rows[y].sort((a, b) => a - b);
      for (let i = 0; i + 1 < row.length; i += 2)
        distance.fill(
          0,
          y * resolution + Math.ceil(row[i]),
          y * resolution + Math.floor(row[i + 1]) + 1,
        );
    }
  }
  const diagonal = step * Math.SQRT2;
  for (let y = 0; y < resolution; y++) {
    for (let x = 0; x < resolution; x++) {
      const i = y * resolution + x;
      let d = distance[i];
      if (x > 0) d = Math.min(d, distance[i - 1] + step);
      if (y > 0) {
        d = Math.min(d, distance[i - resolution] + step);
        if (x > 0) d = Math.min(d, distance[i - resolution - 1] + diagonal);
        if (x + 1 < resolution) d = Math.min(d, distance[i - resolution + 1] + diagonal);
      }
      distance[i] = d;
    }
  }
  for (let y = resolution - 1; y >= 0; y--) {
    for (let x = resolution - 1; x >= 0; x--) {
      const i = y * resolution + x;
      let d = distance[i];
      if (x + 1 < resolution) d = Math.min(d, distance[i + 1] + step);
      if (y + 1 < resolution) {
        d = Math.min(d, distance[i + resolution] + step);
        if (x > 0) d = Math.min(d, distance[i + resolution - 1] + diagonal);
        if (x + 1 < resolution) d = Math.min(d, distance[i + resolution + 1] + diagonal);
      }
      distance[i] = d;
    }
  }
  return {
    data: Uint8Array.from(distance, (d) => Math.round(Math.min(1, d / falloff) * 255)),
    resolution,
    min,
    size,
  };
}
