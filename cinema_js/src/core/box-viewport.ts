// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CameraState } from './camera.ts';
import { projectionExtents } from './projection.ts';
import { cross, dot, normalize } from './vec3.ts';
import type { Box } from './views.ts';

/** Whether the box's bounding sphere projects wholly inside the orthographic viewport. */
export function sphereInsideViewport(
  box: Box,
  camera: CameraState,
  viewport: { width: number; height: number },
): boolean {
  const { width, height } = viewport;
  if (width <= 0 || height <= 0 || camera.height <= 0) return false;
  const right = normalize(cross(camera.direction, camera.up));
  const up = camera.up;
  const halfHeight = camera.height / 2;
  const halfWidth = (halfHeight * width) / height;
  const centre = box.min.map((v, i) => (v + box.max[i]) / 2);
  const radius = Math.hypot(...box.min.map((v, i) => box.max[i] - v)) / 2;
  const offset = centre.map((v, i) => v - camera.target[i]);
  if (camera.projection === 'perspective') {
    const distance = camera.distance as number;
    const depth = distance + dot(offset, camera.direction);
    const x = dot(offset, right);
    const y = dot(offset, up);
    const extents = projectionExtents(camera, viewport);
    // Each side plane's inward distance to the sphere's centre must exceed its radius.
    // Plane normals are not unit: divide by hypot(1, slope) before comparing.
    const slopes = [
      extents.left / distance,
      extents.right / distance,
      extents.bottom / distance,
      extents.top / distance,
    ];
    return (
      depth > radius &&
      x - slopes[0] * depth >= radius * Math.hypot(1, slopes[0]) &&
      slopes[1] * depth - x >= radius * Math.hypot(1, slopes[1]) &&
      y - slopes[2] * depth >= radius * Math.hypot(1, slopes[2]) &&
      slopes[3] * depth - y >= radius * Math.hypot(1, slopes[3])
    );
  }
  return (
    Math.abs(dot(offset, right)) + radius <= halfWidth &&
    Math.abs(dot(offset, up)) + radius <= halfHeight
  );
}
