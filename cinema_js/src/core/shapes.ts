// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Overlay geometry in model millimetres, independent of the renderer. */
export type Point3 = [number, number, number];
export type ShapeStyle = {
  color: string;
  opacity?: number;
  width?: number;
  dash?: [number, number];
  /**
   * 'model' draws both visible and faded covered passes without writing depth. Its lines, points
   * and arrowheads are moved slightly towards the camera, so those lying on a face stay visible.
   */
  depth?: 'normal' | 'front' | 'offset' | 'model';
  /** Draw a line after translucent surfaces in the same overlay. */
  onTop?: boolean;
  halo?: { color: string; width: number };
  lit?: boolean;
};
export type Shape =
  | { type: 'box'; min: Point3; max: Point3; style: ShapeStyle }
  | { type: 'line'; points: Point3[]; arrows?: 'start' | 'end' | 'both'; style: ShapeStyle }
  | { type: 'tube'; points: Point3[]; radius: number; style: ShapeStyle }
  | { type: 'polygon'; points: Point3[]; style: ShapeStyle }
  | { type: 'point'; position: Point3; diameter: number; style: ShapeStyle }
  | { type: 'label'; position: Point3; text: string; className?: string; style: ShapeStyle }
  | { type: 'dimension'; a: Point3; b: Point3; text?: string; style: ShapeStyle };

export type Triangles = { positions: Float32Array; triangles: Uint32Array };

/** Six outward-facing quads, including separate vertices for flat face normals. */
export function boxTriangles(min: Point3, max: Point3): Triangles {
  const [x, y, z] = min;
  const [X, Y, Z] = max;
  const corners: Point3[] = [
    [x, y, z],
    [X, y, z],
    [X, Y, z],
    [x, Y, z],
    [x, y, Z],
    [X, y, Z],
    [X, Y, Z],
    [x, Y, Z],
  ];
  const faces = [
    [3, 2, 1, 0],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [1, 2, 6, 5],
    [2, 3, 7, 6],
    [3, 0, 4, 7],
  ];
  const positions = faces.flatMap((face) => face.flatMap((i) => corners[i]));
  return {
    positions: new Float32Array(positions),
    triangles: new Uint32Array(
      faces.flatMap((_, i) => [i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3]),
    ),
  };
}

const sub = (a: Point3, b: Point3): Point3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const cross = (a: Point3, b: Point3): Point3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const unit = (v: Point3): Point3 => {
  const n = Math.hypot(...v) || 1;
  return v.map((x) => x / n) as Point3;
};

/** Ear clipping on the dominant plane of a flat polygon, including concave outlines. */
/**
 * Whether a triangle's corners are in a line, so it covers nothing. Any other triangle is drawn as
 * it is: a face highlighted triangle by triangle makes thousands of them.
 */
export function inLine(a: Point3, b: Point3, c: Point3): boolean {
  const u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
  const v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
  return (
    u[1] * v[2] - u[2] * v[1] === 0 &&
    u[2] * v[0] - u[0] * v[2] === 0 &&
    u[0] * v[1] - u[1] * v[0] === 0
  );
}

export function polygonTriangles(points: Point3[]): Triangles {
  const positions = new Float32Array(points.flat());
  if (points.length < 3) return { positions, triangles: new Uint32Array() };
  if (points.length === 3) {
    const [a, b, c] = points;
    return { positions, triangles: inLine(a, b, c) ? new Uint32Array() : Uint32Array.of(0, 1, 2) };
  }
  let normal: Point3 = [0, 0, 0];
  for (let i = 0; i < points.length; i++) {
    const a = points[i],
      b = points[(i + 1) % points.length];
    normal = [
      normal[0] + (a[1] - b[1]) * (a[2] + b[2]),
      normal[1] + (a[2] - b[2]) * (a[0] + b[0]),
      normal[2] + (a[0] - b[0]) * (a[1] + b[1]),
    ];
  }
  const axis = normal.map(Math.abs).indexOf(Math.max(...normal.map(Math.abs)));
  const xy = points.map((p) =>
    axis === 0 ? [p[1], p[2]] : axis === 1 ? [p[2], p[0]] : [p[0], p[1]],
  );
  const area = xy.reduce((sum, p, i) => {
    const q = xy[(i + 1) % xy.length];
    return sum + p[0] * q[1] - q[0] * p[1];
  }, 0);
  const sign = Math.sign(area);
  const turn = (a: number, b: number, c: number) =>
    (xy[b][0] - xy[a][0]) * (xy[c][1] - xy[a][1]) - (xy[b][1] - xy[a][1]) * (xy[c][0] - xy[a][0]);
  const remaining = points.map((_, i) => i);
  const triangles: number[] = [];
  while (remaining.length > 3) {
    let clipped = false;
    for (let j = 0; j < remaining.length; j++) {
      const a = remaining[(j + remaining.length - 1) % remaining.length],
        b = remaining[j],
        c = remaining[(j + 1) % remaining.length];
      if (turn(a, b, c) * sign <= 1e-10) continue;
      if (
        remaining.some(
          (p) =>
            p !== a &&
            p !== b &&
            p !== c &&
            turn(a, b, p) * sign >= -1e-10 &&
            turn(b, c, p) * sign >= -1e-10 &&
            turn(c, a, p) * sign >= -1e-10,
        )
      )
        continue;
      triangles.push(a, b, c);
      remaining.splice(j, 1);
      clipped = true;
      break;
    }
    if (!clipped) break;
  }
  if (remaining.length === 3 && sign) triangles.push(...remaining);
  return { positions, triangles: new Uint32Array(triangles) };
}

/** Samples a centripetal Catmull-Rom spline and makes rings around its tangent. */
export function tubeTriangles(points: Point3[], radius: number, sides = 10): Triangles {
  if (points.length < 2 || radius <= 0 || sides < 3)
    return { positions: new Float32Array(), triangles: new Uint32Array() };
  const distance = (a: Point3, b: Point3) => Math.max(1e-4, Math.sqrt(Math.hypot(...sub(a, b))));
  const sample = (i: number, t: number): Point3 => {
    const p0 = points[Math.max(0, i - 1)],
      p1 = points[i],
      p2 = points[i + 1],
      p3 = points[Math.min(points.length - 1, i + 2)];
    const t0 = 0,
      t1 = distance(p0, p1),
      t2 = t1 + distance(p1, p2),
      t3 = t2 + distance(p2, p3);
    const d1 = t2 - t0,
      d2 = t3 - t1,
      dt = t2 - t1;
    return p1.map((v, k) => {
      const m1 = (p2[k] - p1[k]) / dt - (p2[k] - p0[k]) / d1 + (p1[k] - p0[k]) / t1;
      const m2 = (p2[k] - p1[k]) / dt - (p3[k] - p1[k]) / d2 + (p3[k] - p2[k]) / (t3 - t2);
      return (
        (2 * t ** 3 - 3 * t * t + 1) * v +
        (t ** 3 - 2 * t * t + t) * m1 * dt +
        (-2 * t ** 3 + 3 * t * t) * p2[k] +
        (t ** 3 - t * t) * m2 * dt
      );
    }) as Point3;
  };
  const count = (points.length - 1) * 16;
  const center = (j: number) =>
    sample(Math.min(points.length - 2, Math.floor(j / 16)), j === count ? 1 : (j % 16) / 16);
  const positions: number[] = [],
    triangles: number[] = [];
  for (let j = 0; j <= count; j++) {
    const p = center(j),
      tangent = unit(sub(center(Math.min(count, j + 1)), center(Math.max(0, j - 1))));
    const helper: Point3 = Math.abs(tangent[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0];
    const u = unit(cross(tangent, helper)),
      v = cross(tangent, u);
    for (let k = 0; k < sides; k++) {
      const theta = (2 * Math.PI * k) / sides;
      positions.push(
        ...p.map((coord, a) => coord + radius * (u[a] * Math.cos(theta) + v[a] * Math.sin(theta))),
      );
      if (j < count) {
        const a = j * sides + k,
          b = j * sides + ((k + 1) % sides);
        triangles.push(a, b, b + sides, a, b + sides, a + sides);
      }
    }
  }
  return { positions: new Float32Array(positions), triangles: new Uint32Array(triangles) };
}
