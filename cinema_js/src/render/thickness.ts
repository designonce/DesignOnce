// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Thickness colouring (Cinema's `computed-material: thickness`). Each vertex of a body is given
// the wall thickness under it: the distance along a ray from the vertex into the body, against
// its normal, to the first triangle the ray meets, found through a bounding volume hierarchy over
// the body's triangles (core/bvh.ts). The values are a vertex attribute of the body's geometry,
// shared by every instance; a material maps them to colours over a range. A vertex whose ray
// meets nothing, as on an open sheet, has no thickness and is drawn grey.

import {
  BufferAttribute,
  type BufferGeometry,
  Color,
  type MeshStandardMaterial,
  Vector2,
} from 'three';
import { Bvh } from '../core/bvh.ts';

/** The value of a vertex with no thickness. */
export const NO_THICKNESS = -1;
/** The colour of a vertex with no thickness. */
const NO_THICKNESS_COLOR = new Color('#9a9a9a');

/**
 * The thickness under each vertex of `geometry`, in its own units: its `position` and `normal`
 * attributes, and its index of triangles (or every three vertices without one).
 */
export function measureThickness(geometry: BufferGeometry): Float32Array {
  const position = geometry.getAttribute('position');
  const normal = geometry.getAttribute('normal');
  const index = geometry.getIndex();
  const vertices = position.count;
  const triangles = index ? index.count / 3 : vertices / 3;
  const corner = (t: number, j: number) => (index ? index.getX(t * 3 + j) : t * 3 + j);
  const p = new Float64Array(vertices * 3);
  for (let v = 0; v < vertices; v++) {
    p[v * 3] = position.getX(v);
    p[v * 3 + 1] = position.getY(v);
    p[v * 3 + 2] = position.getZ(v);
  }
  const boxes = new Float64Array(triangles * 6);
  let low = [Infinity, Infinity, Infinity];
  let high = [-Infinity, -Infinity, -Infinity];
  for (let t = 0; t < triangles; t++) {
    for (let k = 0; k < 3; k++) {
      const a = p[corner(t, 0) * 3 + k];
      const b = p[corner(t, 1) * 3 + k];
      const c = p[corner(t, 2) * 3 + k];
      boxes[t * 6 + k] = Math.min(a, b, c);
      boxes[t * 6 + 3 + k] = Math.max(a, b, c);
    }
  }
  for (let v = 0; v < vertices; v++) {
    low = low.map((x, k) => Math.min(x, p[v * 3 + k]));
    high = high.map((x, k) => Math.max(x, p[v * 3 + k]));
  }
  const size = Math.hypot(...high.map((x, k) => x - low[k])) || 1;
  // The ray starts this far inside, so the triangles at its own vertex are behind it.
  const start = size * 1e-5;
  const bvh = new Bvh(boxes);
  const out = new Float32Array(vertices);
  const origin = [0, 0, 0];
  const direction = [0, 0, 0];
  for (let v = 0; v < vertices; v++) {
    const n = [normal.getX(v), normal.getY(v), normal.getZ(v)];
    const length = Math.hypot(n[0], n[1], n[2]);
    if (!(length > 0)) {
      out[v] = NO_THICKNESS;
      continue;
    }
    for (let k = 0; k < 3; k++) {
      direction[k] = -n[k] / length;
      origin[k] = p[v * 3 + k] + direction[k] * start;
    }
    const hit = bvh.castRay(origin, direction, (t, far) =>
      meet(p, corner, t, origin, direction, far),
    );
    out[v] = hit ? hit.t + start : NO_THICKNESS;
  }
  return out;
}

/** Where a ray meets triangle `t`, either side, as its `t` from 0 to `far`; `Infinity` if not. */
function meet(
  p: Float64Array,
  corner: (t: number, j: number) => number,
  t: number,
  o: number[],
  d: number[],
  far: number,
): number {
  const a = corner(t, 0) * 3;
  const b = corner(t, 1) * 3;
  const c = corner(t, 2) * 3;
  const e1 = [p[b] - p[a], p[b + 1] - p[a + 1], p[b + 2] - p[a + 2]];
  const e2 = [p[c] - p[a], p[c + 1] - p[a + 1], p[c + 2] - p[a + 2]];
  const h = [d[1] * e2[2] - d[2] * e2[1], d[2] * e2[0] - d[0] * e2[2], d[0] * e2[1] - d[1] * e2[0]];
  const det = e1[0] * h[0] + e1[1] * h[1] + e1[2] * h[2];
  if (Math.abs(det) < 1e-18) return Infinity;
  const s = [o[0] - p[a], o[1] - p[a + 1], o[2] - p[a + 2]];
  const u = (s[0] * h[0] + s[1] * h[1] + s[2] * h[2]) / det;
  if (u < 0 || u > 1) return Infinity;
  const q = [s[1] * e1[2] - s[2] * e1[1], s[2] * e1[0] - s[0] * e1[2], s[0] * e1[1] - s[1] * e1[0]];
  const v = (d[0] * q[0] + d[1] * q[1] + d[2] * q[2]) / det;
  if (v < 0 || u + v > 1) return Infinity;
  const along = (e2[0] * q[0] + e2[1] * q[1] + e2[2] * q[2]) / det;
  return along > 0 && along <= far ? along : Infinity;
}

/** Puts the thickness of each vertex on `geometry`, as its `thickness` attribute. */
export function setThickness(geometry: BufferGeometry): Float32Array {
  const values = measureThickness(geometry);
  // Frees the GPU's copy of the old values: Three.js frees only the attributes a geometry has.
  if (geometry.getAttribute('thickness')) geometry.dispose();
  geometry.setAttribute('thickness', new BufferAttribute(values, 1));
  return values;
}

/** The share of vertices, at each end, that the automatic range leaves out. */
export const RANGE_CUT = 0.05;

/**
 * The automatic range of the thickness look over every vertex of `lists` with a thickness: from the
 * 5th to the 95th percentile. A ray from a vertex on an edge can run the length of the part, so a
 * few vertices are far thicker than any wall, and a range to the greatest would colour every wall
 * as thin; the vertices left out take the colour at the end nearer them.
 */
export function thicknessRange(...lists: Float32Array[]): [number, number] | null {
  let count = 0;
  for (const values of lists) for (const x of values) if (x !== NO_THICKNESS) count += 1;
  if (count === 0) return null;
  const all = new Float32Array(count);
  let at = 0;
  for (const values of lists) for (const x of values) if (x !== NO_THICKNESS) all[at++] = x;
  all.sort();
  const cut = Math.floor(RANGE_CUT * (count - 1));
  return [all[cut], all[count - 1 - cut]];
}

/** The uniforms of a thickness material: its range and its colours, thinnest first. */
export type ThicknessUniforms = {
  thicknessRange: { value: Vector2 };
  thicknessColors: { value: Color[] };
  thicknessCount: { value: number };
};

/**
 * Makes a material, already reading a style texture, colour its surface by the `thickness`
 * attribute: from `colors[0]` at the range's least to the last colour at its greatest, between
 * them in equal steps. Gives the uniforms, to set the range and colours later; `shared` are the
 * uniforms of another material to use, so that both change together.
 */
export function useThickness(
  material: MeshStandardMaterial,
  colors: string[],
  shared?: ThicknessUniforms,
): ThicknessUniforms {
  const uniforms: ThicknessUniforms = shared ?? {
    thicknessRange: { value: new Vector2(0, 1) },
    thicknessColors: {
      value: [0, 1, 2, 3].map((i) => new Color(colors[Math.min(i, colors.length - 1)])),
    },
    thicknessCount: { value: colors.length },
  };
  const styled = material.onBeforeCompile;
  material.onBeforeCompile = (shader, renderer) => {
    styled.call(material, shader, renderer);
    Object.assign(shader.uniforms, uniforms);
    shader.uniforms.thicknessNone = { value: NO_THICKNESS_COLOR };
    shader.vertexShader = shader.vertexShader
      .replace(
        '#include <common>',
        `#include <common>
attribute float thickness;
out float vThickness;`,
      )
      .replace(
        '#include <begin_vertex>',
        `#include <begin_vertex>
vThickness = thickness;`,
      );
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        `#include <common>
uniform vec2 thicknessRange;
uniform vec3 thicknessColors[4];
uniform int thicknessCount;
uniform vec3 thicknessNone;
in float vThickness;`,
      )
      .replace(
        'diffuseColor.a *= vStyle.a - 2.0 * styleMode;',
        `diffuseColor.a *= vStyle.a - 2.0 * styleMode;
if (vThickness < 0.0) {
  diffuseColor.rgb = thicknessNone;
} else {
  float span = max(thicknessRange.y - thicknessRange.x, 1e-9);
  float at = clamp((vThickness - thicknessRange.x) / span, 0.0, 1.0) * float(thicknessCount - 1);
  int below = min(int(floor(at)), thicknessCount - 2);
  diffuseColor.rgb = mix(thicknessColors[below], thicknessColors[below + 1], at - float(below));
}`,
      );
  };
  return uniforms;
}
