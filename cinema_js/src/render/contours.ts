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

/** Numbers per boundary in `Topology.boundaries`: start, direction, squared length, box. */
const STRIDE = 13;

/**
 * What `contourSegments` needs of a face's mesh that is the same in every view. Camera moves make
 * the contours again each frame, so this is made once per mesh.
 */
type Topology = {
  positions: Float32Array;
  triangles: Uint32Array;
  /** The mesh edges only one triangle uses, by `edgeKey`. */
  boundaryEdges: Set<number>;
  /**
   * Each boundary edge longer than zero: its start, its direction to its end, the squared length
   * of that, and a box round it, widened by more than the distance `onBoundary` accepts, so that a
   * span outside the box can not lie along the edge.
   */
  boundaries: Float64Array;
  /** The boundaries' boxes in slices across one axis, so that `onBoundary` tests only a few. */
  slices: Slices;
};

/**
 * Equal slices across the axis along which the boundaries spread most, each listing the offsets in
 * `boundaries` of the boxes that reach into it: those of slice `i` are
 * `items[starts[i]]` to `items[starts[i + 1] - 1]`.
 */
type Slices = {
  axis: number;
  origin: number;
  width: number;
  starts: Uint32Array;
  items: Uint32Array;
};

/** At most this many slices; a span across more of them tests every boundary. */
const MAX_SLICES = 1024;
const MAX_SPAN_SLICES = 8;

/** Sorts the boundaries' boxes into `Slices`, about two boxes to a slice. */
function slice(boundaries: Float64Array): Slices {
  const count = boundaries.length / STRIDE;
  let axis = 0,
    origin = 0,
    extent = 0;
  for (let a = 0; a < 3; a++) {
    let low = Infinity,
      high = -Infinity;
    for (let k = 0; k < boundaries.length; k += STRIDE) {
      low = Math.min(low, boundaries[k + 7 + a]);
      high = Math.max(high, boundaries[k + 10 + a]);
    }
    if (high - low > extent) [axis, origin, extent] = [a, low, high - low];
  }
  const slices = extent > 0 ? Math.max(1, Math.min(MAX_SLICES, Math.ceil(count / 2))) : 1;
  const width = extent > 0 ? extent / slices : 1;
  const range = (k: number) => [
    Math.min(slices - 1, Math.max(0, Math.floor((boundaries[k + 7 + axis] - origin) / width))),
    Math.min(slices - 1, Math.max(0, Math.floor((boundaries[k + 10 + axis] - origin) / width))),
  ];
  const starts = new Uint32Array(slices + 1);
  for (let k = 0; k < boundaries.length; k += STRIDE) {
    const [first, last] = range(k);
    for (let i = first; i <= last; i++) starts[i + 1]++;
  }
  for (let i = 0; i < slices; i++) starts[i + 1] += starts[i];
  const items = new Uint32Array(starts[slices]);
  const filled = starts.slice(0, slices);
  for (let k = 0; k < boundaries.length; k += STRIDE) {
    const [first, last] = range(k);
    for (let i = first; i <= last; i++) items[filled[i]++] = k;
  }
  return { axis, origin, width, starts, items };
}

const topologies = new WeakMap<FaceMesh, Topology>();

/** The face's `Topology`, made again when its mesh arrays change. */
function topology(face: FaceMesh): Topology {
  const known = topologies.get(face);
  if (known && known.positions === face.positions && known.triangles === face.triangles)
    return known;
  const points = face.positions;
  const vertices = points.length / 3;
  const edgeCounts = new Map<number, number>();
  for (let i = 0; i < face.triangles.length; i += 3)
    for (const [a, b] of TRIANGLE_EDGES) {
      const key = edgeKey(face.triangles[i + a], face.triangles[i + b], vertices);
      edgeCounts.set(key, (edgeCounts.get(key) ?? 0) + 1);
    }
  const boundaryEdges = new Set<number>();
  const boundaries: number[] = [];
  for (const [key, count] of edgeCounts) {
    if (count !== 1) continue;
    boundaryEdges.add(key);
    const i = Math.floor(key / vertices),
      j = key % vertices;
    const px = points[i * 3],
      py = points[i * 3 + 1],
      pz = points[i * 3 + 2];
    const dx = points[j * 3] - px,
      dy = points[j * 3 + 1] - py,
      dz = points[j * 3 + 2] - pz;
    const length = dx * dx + dy * dy + dz * dz;
    if (length < 1e-20) continue;
    // Twice the distance `onBoundary` accepts, and more than its rounding.
    const size =
      Math.max(Math.abs(px), Math.abs(py), Math.abs(pz)) +
      Math.max(Math.abs(dx), Math.abs(dy), Math.abs(dz));
    const margin = 2e-7 * Math.sqrt(length) + 1e-9 * (1 + size);
    boundaries.push(
      px,
      py,
      pz,
      dx,
      dy,
      dz,
      length,
      Math.min(px, px + dx) - margin,
      Math.min(py, py + dy) - margin,
      Math.min(pz, pz + dz) - margin,
      Math.max(px, px + dx) + margin,
      Math.max(py, py + dy) + margin,
      Math.max(pz, pz + dz) + margin,
    );
  }
  const boxes = Float64Array.from(boundaries);
  const made = {
    positions: face.positions,
    triangles: face.triangles,
    boundaryEdges,
    boundaries: boxes,
    slices: slice(boxes),
  };
  topologies.set(face, made);
  return made;
}

/** One number for the mesh edge between vertices `a` and `b`, either way round. */
function edgeKey(a: number, b: number, vertices: number): number {
  return Math.min(a, b) * vertices + Math.max(a, b);
}

/**
 * Whether the span from `a` to `b` runs along a CAD boundary edge, not only touching it at one
 * point: a crossing at one boundary point is still a contour.
 */
function onBoundary(
  { boundaries, slices }: Topology,
  a: Float64Array,
  at: number,
  bt: number,
): boolean {
  const ax = a[at],
    ay = a[at + 1],
    az = a[at + 2],
    bx = a[bt],
    by = a[bt + 1],
    bz = a[bt + 2];
  const min = [Math.min(ax, bx), Math.min(ay, by), Math.min(az, bz)];
  const max = [Math.max(ax, bx), Math.max(ay, by), Math.max(az, bz)];
  const along = (k: number) => {
    if (
      max[0] < boundaries[k + 7] ||
      max[1] < boundaries[k + 8] ||
      max[2] < boundaries[k + 9] ||
      min[0] > boundaries[k + 10] ||
      min[1] > boundaries[k + 11] ||
      min[2] > boundaries[k + 12]
    )
      return false;
    const px = boundaries[k],
      py = boundaries[k + 1],
      pz = boundaries[k + 2],
      dx = boundaries[k + 3],
      dy = boundaries[k + 4],
      dz = boundaries[k + 5],
      length = boundaries[k + 6];
    const ta = ((ax - px) * dx + (ay - py) * dy + (az - pz) * dz) / length;
    const tb = ((bx - px) * dx + (by - py) * dy + (bz - pz) * dz) / length;
    const tolerance = 1e-7 * Math.sqrt(length);
    return (
      Math.hypot(ax - px - ta * dx, ay - py - ta * dy, az - pz - ta * dz) < tolerance &&
      Math.hypot(bx - px - tb * dx, by - py - tb * dy, bz - pz - tb * dz) < tolerance &&
      Math.min(1, Math.max(ta, tb)) - Math.max(0, Math.min(ta, tb)) > 1e-7
    );
  };
  const { axis, origin, width, starts, items } = slices;
  const last = starts.length - 2;
  const index = (v: number) => Math.min(last, Math.max(0, Math.floor((v - origin) / width)));
  const first = index(min[axis]),
    end = index(max[axis]);
  if (end - first >= MAX_SPAN_SLICES) {
    for (let k = 0; k < boundaries.length; k += STRIDE) if (along(k)) return true;
    return false;
  }
  for (let i = first; i <= end; i++)
    for (let n = starts[i]; n < starts[i + 1]; n++) if (along(items[n])) return true;
  return false;
}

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
  const vertices = points.length / 3;
  const values = new Float64Array(vertices);
  const faceTopology = topology(face);
  const { boundaryEdges } = faceTopology;
  const onEdge = new Set<number>();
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
  // Up to three crossings of one triangle, three numbers each.
  const crossings = new Float64Array(9);
  for (let i = 0; i < face.triangles.length; i += 3) {
    indices[0] = face.triangles[i];
    indices[1] = face.triangles[i + 1];
    indices[2] = face.triangles[i + 2];
    let count = 0;
    let zeroEdge = false;
    for (const [a, b] of TRIANGLE_EDGES) {
      const ia = indices[a],
        ib = indices[b];
      const fa = values[ia],
        fb = values[ib];
      if (!Number.isFinite(fa) || !Number.isFinite(fb)) continue;
      if (fa === 0 && fb === 0) {
        zeroEdge = true;
        const key = edgeKey(ia, ib, vertices);
        if (
          !onEdge.has(key) &&
          !boundaryEdges.has(key) &&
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
      const x = points[ia * 3] * (1 - t) + points[ib * 3] * t,
        y = points[ia * 3 + 1] * (1 - t) + points[ib * 3 + 1] * t,
        z = points[ia * 3 + 2] * (1 - t) + points[ib * 3 + 2] * t;
      let seen = false;
      for (let q = 0; q < count * 3 && !seen; q += 3)
        seen =
          Math.abs(crossings[q] - x) < 1e-9 &&
          Math.abs(crossings[q + 1] - y) < 1e-9 &&
          Math.abs(crossings[q + 2] - z) < 1e-9;
      if (seen) continue;
      crossings[count * 3] = x;
      crossings[count * 3 + 1] = y;
      crossings[count * 3 + 2] = z;
      count++;
    }
    if (!zeroEdge && count === 2 && !onBoundary(faceTopology, crossings, 0, 3)) {
      starts.push(crossings[0], crossings[1], crossings[2]);
      ends.push(crossings[3], crossings[4], crossings[5]);
    }
  }
  return { starts: new Float32Array(starts), ends: new Float32Array(ends) };
}
