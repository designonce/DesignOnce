// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CameraState, ViewOffset } from './camera.ts';
import type { Box, Vec3Like } from './views.ts';

/** The dimensions of a picture in CSS pixels. */
export type Viewport = { width: number; height: number };
export type Ray = { origin: [number, number, number]; direction: [number, number, number] };
const dot = (a: Vec3Like, b: Vec3Like) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const unit = (v: Vec3Like): [number, number, number] => {
  const length = Math.hypot(...v);
  return [v[0] / length, v[1] / length, v[2] / length];
};
const add = (a: Vec3Like, b: Vec3Like, factor = 1): [number, number, number] => [
  a[0] + b[0] * factor,
  a[1] + b[1] * factor,
  a[2] + b[2] * factor,
];

function basis(state: CameraState) {
  const d = state.direction;
  const u = state.up;
  const right = unit([
    d[1] * u[2] - d[2] * u[1],
    d[2] * u[0] - d[0] * u[2],
    d[0] * u[1] - d[1] * u[0],
  ]);
  return { right, up: u, direction: d };
}

/** Extents on the target plane; x is right and y is up. */
export function projectionExtents(
  input: CameraState,
  viewport: Viewport,
): { left: number; right: number; bottom: number; top: number } {
  const state = input as CameraState & { distance: number; filmGauge: number };
  const aspect = input.viewOffset
    ? input.viewOffset.fullWidth / input.viewOffset.fullHeight
    : viewport.width / viewport.height;
  let top = state.height / 2;
  let bottom = -top;
  let left = -top * aspect;
  let right = -left;
  const offset: ViewOffset | undefined = state.viewOffset;
  if (offset) {
    const width = right - left;
    const height = top - bottom;
    left += (offset.x * width) / offset.fullWidth;
    right = left + (offset.width * width) / offset.fullWidth;
    top -= (offset.y * height) / offset.fullHeight;
    bottom = top - (offset.height * height) / offset.fullHeight;
  }
  if (state.projection === 'perspective' && state.filmOffset) {
    const shift = (state.distance * state.filmOffset) / (state.filmGauge * Math.min(aspect, 1));
    left += shift;
    right += shift;
  }
  return { left, right, bottom, top };
}

/** World millimetres per CSS pixel at an axial depth, including cropped perspective views. */
export function pixelWorldSize(state: CameraState, viewport: Viewport, depth: number): number {
  const extent = projectionExtents(state, viewport);
  return (
    ((extent.top - extent.bottom) / viewport.height) *
    (state.projection === 'perspective' ? depth / (state.distance as number) : 1)
  );
}

/** Project a world point to CSS pixels. Depth is distance along the optical axis in mm. */
export function project(
  input: CameraState,
  viewport: Viewport,
  point: Vec3Like,
): { x: number; y: number; depth: number; visible: boolean } {
  return projector(input, viewport)(point);
}

/**
 * `project` for one camera and viewport, with the camera's axes and extents found once: for code
 * that projects many points.
 */
export function projector(
  input: CameraState,
  viewport: Viewport,
): (point: Vec3Like) => { x: number; y: number; depth: number; visible: boolean } {
  const state = input as CameraState & { distance: number };
  const { right, up, direction } = basis(state);
  const extent = projectionExtents(state, viewport);
  const perspective = state.projection === 'perspective';
  const axisAligned = !perspective && !state.viewOffset;
  const scale = viewport.height / state.height;
  const [tx, ty, tz] = state.target;
  return (point) => {
    const delta: [number, number, number] = [point[0] - tx, point[1] - ty, point[2] - tz];
    const axial = dot(delta, direction);
    const depth = perspective ? state.distance + axial : axial;
    const factor = perspective ? state.distance / depth : 1;
    const x = axisAligned
      ? viewport.width / 2 + dot(delta, right) * scale
      : ((dot(delta, right) * factor - extent.left) / (extent.right - extent.left)) *
        viewport.width;
    const y = axisAligned
      ? viewport.height / 2 - dot(delta, up) * scale
      : ((extent.top - dot(delta, up) * factor) / (extent.top - extent.bottom)) * viewport.height;
    return {
      x,
      y,
      depth,
      visible:
        depth > 0 || !perspective
          ? x >= 0 && y >= 0 && x <= viewport.width && y <= viewport.height
          : false,
    };
  };
}

/** Reverse `project`, using its axial depth. */
export function unproject(
  input: CameraState,
  viewport: Viewport,
  x: number,
  y: number,
  depth: number,
): [number, number, number] {
  const state = input as CameraState & { distance: number };
  const { right, up, direction } = basis(state);
  const e = projectionExtents(state, viewport);
  const factor = state.projection === 'perspective' ? depth / state.distance : 1;
  const h = (e.left + (x / viewport.width) * (e.right - e.left)) * factor;
  const v = (e.top - (y / viewport.height) * (e.top - e.bottom)) * factor;
  return add(
    add(add(state.target, right, h), up, v),
    direction,
    state.projection === 'perspective' ? depth - state.distance : depth,
  );
}

/** World ray passing through a CSS pixel. */
export function pixelRay(input: CameraState, viewport: Viewport, x: number, y: number): Ray {
  const state = input as CameraState & { distance: number };
  const point = unproject(
    state,
    viewport,
    x,
    y,
    state.projection === 'perspective' ? state.distance : 0,
  );
  if (state.projection === 'perspective') {
    const origin = add(state.target, state.direction, -state.distance);
    return {
      origin,
      direction: unit(point.map((v, i) => v - origin[i]) as [number, number, number]),
    };
  }
  return { origin: point, direction: unit(state.direction) };
}

/** Positive clipping distances for the geometry in a box, with room for overlays. */
export function depthRange(input: CameraState, bounds: Box | null): { near: number; far: number } {
  const state = input as CameraState & { distance: number };
  if (state.projection !== 'perspective') {
    const radius = bounds
      ? Math.hypot(...bounds.max.map((v, i) => (v - bounds.min[i]) / 2))
      : state.height;
    return { near: -radius * 2 - state.height, far: radius * 2 + state.height };
  }
  if (!bounds) {
    const near = Math.max(state.distance * 0.001, 0.001);
    return { near, far: Math.max(state.distance * 10, near * 2) };
  }
  const eye = add(state.target, state.direction, -state.distance);
  const depths = [0, 1].flatMap((a) =>
    [0, 1].flatMap((b) =>
      [0, 1].map((c) =>
        dot(
          [
            a ? bounds.max[0] - eye[0] : bounds.min[0] - eye[0],
            b ? bounds.max[1] - eye[1] : bounds.min[1] - eye[1],
            c ? bounds.max[2] - eye[2] : bounds.min[2] - eye[2],
          ],
          state.direction,
        ),
      ),
    ),
  );
  const nearest = Math.min(...depths);
  const farthest = Math.max(...depths);
  const near = Math.max(0.001, Math.min(state.distance * 0.01, nearest * 0.5));
  return { near, far: Math.max(Math.max(state.distance, farthest) * 1.1, near * 2) };
}
