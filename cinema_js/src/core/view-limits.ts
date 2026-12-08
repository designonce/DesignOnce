// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// How far the controls zoom and pan (DESIGN.md §8.1.2), so the model is never lost in the distance
// or off to one side, nor drawn nearer than float32 precision allows.
//
// - Out (`zoomOutLimit`): the model's bounding sphere, seen as a disc, covers at least that share
//   of the view's area.
// - In: Cinema's rule (`fog_view/src/clip_depth.rs`): the larger of a float32 step at the largest
//   coordinate drawn and the depth range's float32 resolution is at most a quarter of a device
//   pixel. Nearer, faces, edges and their depth tests break up.
// - Sideways (`panLimit`): the model's box on the screen always touches an area that many times the
//   viewport's width and height, about the same centre.

import type { CameraState } from './camera.ts';
import { projectionExtents } from './projection.ts';
import { cross, dot, normalize } from './vec3.ts';
import type { Box, Vec3Like } from './views.ts';

/** Cinema's largest rounding allowed, in device pixels. */
export const DEPTH_MAX_QUANTIZATION_PIXELS = 0.25;
/** The spacing of float32 numbers at 1. */
const F32_EPSILON = 2 ** -23;

/** The spacing of float32 numbers at `x`. */
export function f32Step(x: number): number {
  const a = Math.abs(x);
  if (a < 2 ** -126) {
    return 2 ** -149;
  }
  return 2 ** (Math.floor(Math.log2(a)) - 23);
}

export type HeightLimits = {
  /** The least height in mm: nearer, float32 rounding passes a quarter of a device pixel. */
  min: number;
  /** The greatest height in mm: further, the model covers less than `zoomOutLimit` of the view. */
  max: number;
  /** The rounding at the least height, in mm. */
  quantization: number;
};

/**
 * The heights the controls keep the view within, for a model in `box` seen from a camera at
 * `target`, in a viewport `width` by `height` CSS pixels at `dpr` device pixels to one.
 * `zoomOutLimit` 0 leaves the greatest height unbounded.
 */
export function heightLimits(
  box: Box,
  target: Vec3Like,
  viewport: { width: number; height: number },
  dpr: number,
  zoomOutLimit: number,
): HeightLimits {
  const size = box.max.map((v, i) => v - box.min[i]);
  const radius = Math.max(Math.hypot(...size) / 2, 1e-6);
  const aspect = Math.max(viewport.width, 1) / Math.max(viewport.height, 1);
  // The disc's area over the view's: pi r^2 / (h^2 aspect) >= share.
  const max =
    zoomOutLimit > 0
      ? radius * Math.sqrt(Math.PI / (zoomOutLimit * aspect))
      : Number.POSITIVE_INFINITY;
  // The largest coordinate drawn: a box corner, or the camera, which sits at the target.
  const magnitude = Math.max(
    ...box.min.map(Math.abs),
    ...box.max.map(Math.abs),
    ...target.map(Math.abs),
  );
  // The depth range near the least height: the model's diagonal and 1 mm either side.
  const span = 2 * radius + 2;
  const quantization = Math.max(f32Step(magnitude), F32_EPSILON * span);
  const devicePixels = Math.max(viewport.height, 1) * Math.max(dpr, 1);
  const min = (quantization / DEPTH_MAX_QUANTIZATION_PIXELS) * devicePixels;
  return { min, max: Math.max(max, min), quantization };
}

/**
 * The camera moved sideways, in the view's plane, so the model's box on the screen still touches
 * an area `panLimit` times the viewport's size about its centre; `state` itself when it does, or
 * when `panLimit` is 0. A move it makes does not show: the model is then wholly off the viewport.
 */
export function keepInPanArea(
  state: CameraState,
  box: Box,
  aspect: number,
  panLimit: number,
): CameraState {
  if (!(panLimit > 0)) {
    return state;
  }
  const d = normalize(state.direction);
  const right = normalize(cross(d, normalize(state.up)));
  const up = cross(right, d);
  if (state.projection === 'perspective') {
    const distance = state.distance as number;
    const extents = projectionExtents(state, { width: aspect, height: 1 });
    const centreX = (extents.left + extents.right) / (2 * distance);
    const centreY = (extents.top + extents.bottom) / (2 * distance);
    const halfX = (panLimit * (extents.right - extents.left)) / (2 * distance);
    const halfY = (panLimit * (extents.top - extents.bottom)) / (2 * distance);
    let rightOf = Number.POSITIVE_INFINITY,
      leftOf = Number.NEGATIVE_INFINITY;
    let above = Number.POSITIVE_INFINITY,
      below = Number.NEGATIVE_INFINITY;
    for (let corner = 0; corner < 8; corner++) {
      const p = [0, 1, 2].map(
        (i) => (corner & (1 << i) ? box.max[i] : box.min[i]) - state.target[i],
      );
      const depth = distance + dot(p, d);
      if (depth <= 0) continue;
      const x = dot(p, right),
        y = dot(p, up);
      rightOf = Math.min(rightOf, x - (centreX + halfX) * depth);
      leftOf = Math.max(leftOf, x - (centreX - halfX) * depth);
      above = Math.min(above, y - (centreY + halfY) * depth);
      below = Math.max(below, y - (centreY - halfY) * depth);
    }
    const dx =
      rightOf > 0 && Number.isFinite(rightOf)
        ? rightOf
        : leftOf < 0 && Number.isFinite(leftOf)
          ? leftOf
          : 0;
    const dy =
      above > 0 && Number.isFinite(above) ? above : below < 0 && Number.isFinite(below) ? below : 0;
    return dx || dy
      ? {
          ...state,
          target: state.target.map((v, i) => v + dx * right[i] + dy * up[i]) as [
            number,
            number,
            number,
          ],
        }
      : state;
  }
  let xMin = Number.POSITIVE_INFINITY;
  let xMax = Number.NEGATIVE_INFINITY;
  let yMin = Number.POSITIVE_INFINITY;
  let yMax = Number.NEGATIVE_INFINITY;
  for (let corner = 0; corner < 8; corner += 1) {
    const p = [0, 1, 2].map((i) => (corner & (1 << i) ? box.max[i] : box.min[i]) - state.target[i]);
    const x = dot(p, right);
    const y = dot(p, up);
    xMin = Math.min(xMin, x);
    xMax = Math.max(xMax, x);
    yMin = Math.min(yMin, y);
    yMax = Math.max(yMax, y);
  }
  const halfHeight = (panLimit * state.height) / 2;
  const halfWidth = halfHeight * Math.max(aspect, 1e-9);
  // How far the camera must move along right and up for the box to reach the area's edge.
  const along = (lo: number, hi: number, half: number) =>
    lo > half ? lo - half : hi < -half ? hi + half : 0;
  const dx = along(xMin, xMax, halfWidth);
  const dy = along(yMin, yMax, halfHeight);
  if (dx === 0 && dy === 0) {
    return state;
  }
  const target = state.target.map((v, i) => v + right[i] * dx + up[i] * dy) as [
    number,
    number,
    number,
  ];
  return { ...state, target };
}
