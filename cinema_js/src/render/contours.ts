// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The zero crossings of the view-facing vertex normals on one CAD face. Coordinates returned are
// in the body's frame; placements affect the normals and view directions, not ownership.
import { Matrix3, type Matrix4, OrthographicCamera, type PerspectiveCamera, Vector3 } from 'three';
import type { FaceMesh } from '../kernel/mesh.ts';

const TRIANGLE_EDGES = [
  [0, 1],
  [1, 2],
  [2, 0],
] as const;

export function contourSegments(
  face: FaceMesh,
  matrix: Matrix4,
  camera: OrthographicCamera | PerspectiveCamera,
): { starts: Float32Array; ends: Float32Array } {
  const starts: number[] = [];
  const ends: number[] = [];
  const normalMatrix = new Matrix3().getNormalMatrix(matrix);
  const eye = camera.position;
  const direction = new Vector3(0, 0, 1).applyQuaternion(camera.quaternion);
  const points = face.positions;
  const normals = face.normals;
  const values = new Float64Array(points.length / 3);
  const onEdge = new Set<string>();
  const edgeCounts = new Map<string, number>();
  const edgeKey = (a: number, b: number) => `${Math.min(a, b)}:${Math.max(a, b)}`;
  for (let i = 0; i < face.triangles.length; i += 3)
    for (const [a, b] of TRIANGLE_EDGES) {
      const key = edgeKey(face.triangles[i + a], face.triangles[i + b]);
      edgeCounts.set(key, (edgeCounts.get(key) ?? 0) + 1);
    }
  const boundaries = [...edgeCounts]
    .filter(([, count]) => count === 1)
    .map(([key]) => key.split(':').map(Number));
  // Only overlapping spans are CAD boundaries; a crossing at one boundary point is still a contour.
  const onBoundary = (a: readonly number[], b: readonly number[]) =>
    boundaries.some(([i, j]) => {
      const p = [points[i * 3], points[i * 3 + 1], points[i * 3 + 2]];
      const d = [0, 1, 2].map((axis) => points[j * 3 + axis] - p[axis]);
      const length = d.reduce((sum, v) => sum + v * v, 0);
      if (length < 1e-20) return false;
      const along = (v: readonly number[]) =>
        v.reduce((sum, value, axis) => sum + (value - p[axis]) * d[axis], 0) / length;
      const ta = along(a),
        tb = along(b);
      const distance = (v: readonly number[], t: number) =>
        Math.hypot(...v.map((value, axis) => value - p[axis] - t * d[axis]));
      return (
        distance(a, ta) < 1e-7 * Math.sqrt(length) &&
        distance(b, tb) < 1e-7 * Math.sqrt(length) &&
        Math.min(1, Math.max(ta, tb)) - Math.max(0, Math.min(ta, tb)) > 1e-7
      );
    });
  const n = new Vector3(),
    point = new Vector3(),
    view = new Vector3();
  const orthographic = camera instanceof OrthographicCamera;
  for (let i = 0; i < values.length; i++) {
    const at = i * 3;
    n.set(normals[at], normals[at + 1], normals[at + 2]);
    if (n.lengthSq() < 1e-16) {
      values[i] = NaN;
      continue;
    }
    n.applyMatrix3(normalMatrix).normalize();
    if (!orthographic)
      view
        .copy(eye)
        .sub(point.set(points[at], points[at + 1], points[at + 2]).applyMatrix4(matrix))
        .normalize();
    const facing = n.dot(orthographic ? direction : view);
    values[i] = Math.abs(facing) < 1e-10 ? 0 : facing;
  }
  const indices = [0, 0, 0];
  const crossings: number[][] = [];
  for (let i = 0; i < face.triangles.length; i += 3) {
    indices[0] = face.triangles[i];
    indices[1] = face.triangles[i + 1];
    indices[2] = face.triangles[i + 2];
    crossings.length = 0;
    let zeroEdge = false;
    for (const [a, b] of TRIANGLE_EDGES) {
      const ia = indices[a],
        ib = indices[b];
      const fa = values[ia],
        fb = values[ib];
      if (!Number.isFinite(fa) || !Number.isFinite(fb)) continue;
      if (fa === 0 && fb === 0) {
        zeroEdge = true;
        const key = edgeKey(ia, ib);
        if (
          !onEdge.has(key) &&
          edgeCounts.get(key) !== 1 &&
          Number.isFinite(values[indices[3 - a - b]]) &&
          values[indices[3 - a - b]] !== 0
        ) {
          onEdge.add(key);
          starts.push(points[ia * 3], points[ia * 3 + 1], points[ia * 3 + 2]);
          ends.push(points[ib * 3], points[ib * 3 + 1], points[ib * 3 + 2]);
        }
        break;
      }
      if (fa * fb > 0 || (fa === 0 && fb !== 0)) continue;
      const t = fa === 0 ? 0 : fb === 0 ? 1 : fa / (fa - fb);
      const p = [0, 1, 2].map(
        (axis) => points[ia * 3 + axis] * (1 - t) + points[ib * 3 + axis] * t,
      );
      if (!crossings.some((q) => q.every((v, axis) => Math.abs(v - p[axis]) < 1e-9)))
        crossings.push(p);
    }
    if (!zeroEdge && crossings.length === 2 && !onBoundary(crossings[0], crossings[1])) {
      starts.push(...crossings[0]);
      ends.push(...crossings[1]);
    }
  }
  return { starts: new Float32Array(starts), ends: new Float32Array(ends) };
}
