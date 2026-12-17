// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A part's mesh cut into faces, each with its own points and normals, and its CAD edges sampled
// with golf's `Edge.point_at` (DESIGN.md §6, §7.4).

import { parseColor } from '../core/color.ts';
import { perpendicular } from '../core/surface-grid.ts';
import { cross, dot } from '../core/vec3.ts';
import {
  type BodyScope,
  edgesOf,
  type GolfFace,
  type GolfPart,
  hasMesh,
  type LocalBody,
  meshOf,
  recordId,
  unpack,
} from './golf-types.ts';

import { openingPoints } from './openings.ts';

/** One face's mesh. `triangles` index this face's own points. */
export type FaceMesh = {
  id: string;
  /** The ids of this face's bounding edges, when its source provides them. */
  edges?: string[];
  color?: string;
  positions: Float32Array;
  normals: Float32Array;
  triangles: Uint32Array;
  /** The face's surface, where its source gives it; the surface grid look draws lines along it. */
  surface?: SurfaceFrame;
};

/**
 * The surface under a face: its kind, and its frame in the frame of the face's points: `origin`,
 * then the unit `x` and `z` axes, `z` being a turned surface's axis or a plane's normal. Lengths
 * are in mm and angles in radians, as in golf's transfer file: a cone has radius
 * `radius + h tan(halfAngle)` at height `h`; a torus's `radius` is the radius through the tube's
 * centres. `revolved` is a surface turned about `z` whose profile is not known.
 */
export type SurfaceFrame = {
  kind: 'plane' | 'cylinder' | 'cone' | 'sphere' | 'torus' | 'revolved';
  origin: number[];
  x: number[];
  z: number[];
  radius?: number;
  halfAngle?: number;
  minorRadius?: number;
};

/**
 * One CAD edge as a polyline, with the ids of its vertices: at its start, then at its end. A mark,
 * a curve on a face that bounds nothing, is a line too: its id is golf's, such as `Mark(2v1)`,
 * `face` is the id of its face, and it has no vertices. A thread is drawn as marks: several lines,
 * each with the thread's id as `record`, which picks and highlights use in place of the line's id.
 */
export type EdgeLine = {
  id: string;
  points: Float32Array;
  vertices: string[];
  free?: boolean;
  face?: string;
  record?: string;
};

/** An instance added, moved (a new matrix) or removed (`matrix: null`). */
export type InstanceChange = { path: string; body: string; matrix: number[] | null };

/** The change message for one body (DESIGN.md §6). `whole`: every face and edge is sent. */
export type PointMarker = { id: string; position: Float32Array };

/**
 * A thread that a body records on faces and does not model, in the body's frame, as its faces are
 * shaded: bands of light and dark along the helix of its ridges. `axis` runs the way the thread
 * does from `origin`, and `x` is the unit direction square to it on whose side the middle of a
 * ridge (`external`, on a shaft) or of a groove (in a hole) crosses `phase` along the axis. Only
 * the part of the faces within `extent` along the axis is shaded.
 */
export type ThreadShade = {
  id: string;
  faces: string[];
  origin: number[];
  axis: number[];
  x: number[];
  pitch: number;
  starts: number;
  leftHand: boolean;
  phase: number;
  extent: [number, number];
  external: boolean;
};

export type BodyChanges = {
  /** Replaces the isolated vertices of this body. */
  points?: PointMarker[];
  /** Replaces the threads this body's faces are shaded with. */
  threads?: ThreadShade[];
  model: string;
  body: string;
  whole: boolean;
  faces: FaceMesh[];
  removedFaces: string[];
  edges: EdgeLine[];
  removedEdges: string[];
  bounds: { min: number[]; max: number[] };
  /** Whether the B-rep is a solid, independently of gaps in its mesh. */
  closed: boolean;
  /** Open triangle-side endpoints in the body's frame; absent means no openings. */
  openings?: Float32Array;
  warnings: string[];
};

/** golf's curve kinds, by the numbers golf_js gives them. */
const LINE = 0;
const CIRCLE = 1;

/** The largest turn, in degrees, of one segment of a curve, as golf's mesh allows by default. */
export const DEFAULT_ANGLE = 15;

/** Slack for a segment count that is a whole number but for floating-point rounding. */
const ROUNDING = 1e-9;

/**
 * How many segments an edge is drawn with: within `chord` of the curve, and each turning by at most
 * `angle` degrees, as golf's mesh of the faces next to it does.
 */
export function sampleCount(
  kind: number,
  length: number,
  radius: number | undefined,
  chord: number,
  angle = DEFAULT_ANGLE,
): number {
  if (kind === LINE) {
    return 1;
  }
  if (kind === CIRCLE && radius !== undefined && radius > chord) {
    const turn = Math.min(2 * Math.acos(1 - chord / radius), (angle * Math.PI) / 180);
    return Math.max(1, Math.min(512, Math.ceil(length / radius / turn - ROUNDING)));
  }
  return Math.max(8, Math.min(512, Math.ceil(length / 2)));
}

// golf's FaceNotMeshed issue kind.
const FACE_NOT_MESHED = 5;

/**
 * The part's mesh, cut into faces, or that of the owner of a viewer row on the row's part. `only`
 * limits it to some face ids. A wireframe has no faces: its result is empty, with empty bounds.
 */
export function meshByFace(
  part: GolfPart,
  chord: number,
  angle: number,
  only?: Set<string>,
  next?: Pick<LocalBody, 'scope' | 'owner'>,
): Pick<BodyChanges, 'faces' | 'closed' | 'openings' | 'warnings' | 'bounds'> {
  const owner = next?.owner;
  if (owner && !hasMesh(owner)) {
    return {
      faces: [],
      closed: false,
      warnings: [],
      bounds: { min: [Infinity, Infinity, Infinity], max: [-Infinity, -Infinity, -Infinity] },
    };
  }
  const mesh = meshOf(part, chord, angle, owner);
  const dispose: { free(): void }[] = [mesh];
  try {
    const points = mesh.points();
    const triangles = mesh.triangles();
    const owners = mesh.triangle_face_indices();
    const handles = unpack(mesh.unique_faces());
    for (const face of handles) dispose.push(face);
    const ids = handles.map(recordId);
    const golfFaces = new Map(ids.map((id, i) => [id, handles[i]]));
    const issues = mesh.issues();
    for (const issue of issues) dispose.push(issue);
    const warnings = issues
      .filter((issue) => issue.kind() === FACE_NOT_MESHED)
      .map((issue) => {
        const keys = issue.debug_face_keys();
        try {
          return `faces ${keys.map((k) => k.text()).join(', ')} could not be meshed: ${issue.message()}`;
        } finally {
          for (const key of keys) key.free();
        }
      });
    const openings = openingPoints(points, mesh.open_edges());
    // A sheet can have a closed mesh but has no solid interior to cap.
    const products = owner ? [] : unpack(part.product_bodies());
    const sheets = owner ? [] : unpack(part.product_sheets());
    const closed = owner ? 'into_sheet' in owner : products.length > 0 && sheets.length === 0;
    for (const handle of [...products, ...sheets]) dispose.push(handle);

    const min = [Infinity, Infinity, Infinity];
    const max = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < points.length; i += 3) {
      for (let k = 0; k < 3; k += 1) {
        min[k] = Math.min(min[k], points[i + k]);
        max[k] = Math.max(max[k], points[i + k]);
      }
    }

    const byFace = new Map<string, number[]>();
    owners.forEach((index, t) => {
      const id = ids[index];
      if (!only || only.has(id)) {
        let list = byFace.get(id);
        if (!list) {
          list = [];
          byFace.set(id, list);
        }
        list.push(t);
      }
    });

    const faces: FaceMesh[] = [];
    for (const [id, tris] of byFace) {
      const local = new Map<number, number>();
      const corners: number[] = [];
      for (const t of tris) {
        for (let c = 0; c < 3; c += 1) {
          const global = triangles[t * 3 + c];
          let index = local.get(global);
          if (index === undefined) {
            index = local.size;
            local.set(global, index);
          }
          corners.push(index);
        }
      }
      const positions = new Float32Array(local.size * 3);
      for (const [global, index] of local) {
        positions.set(points.subarray(global * 3, global * 3 + 3), index * 3);
      }
      const averaged = pointNormals(positions, corners);
      const golfFace = golfFaces.get(id);
      const rgba = golfFace?.colour(part);
      const normals = surfaceNormals(part, golfFace, positions, averaged);
      faces.push({
        id,
        edges: golfFace && edgeIds(golfFace, part),
        color: rgba && parseColor({ r: rgba[0], g: rgba[1], b: rgba[2] }, 'face colour', {}),
        positions,
        normals,
        triangles: Uint32Array.from(corners),
        surface: surfaceFrame(part, golfFace, positions, normals),
      });
    }
    return { faces, closed, openings, warnings, bounds: { min, max } };
  } finally {
    for (const handle of dispose) handle.free();
  }
}

function edgeIds(face: GolfFace, part: GolfPart) {
  const edges = unpack(face.edges(part));
  try {
    return edges.map(recordId);
  } finally {
    for (const edge of edges) edge.free();
  }
}

// golf's surface kinds, by the numbers golf_js gives them.
const PLANE = 0;
const CYLINDER = 1;
const REVOLUTION = 5;

type V3 = [number, number, number];

/**
 * The surface of a face meshed here, for the surface grid look. A plane's frame comes from its
 * points and a cylinder's axis is fitted to them, as `surfaceNormals` does. A cone, sphere, torus or
 * surface of revolution takes golf's axis, kept only if the face's normals meet it, and its profile
 * is not known (`revolved`). Other faces have none.
 */
function surfaceFrame(
  part: GolfPart,
  face: GolfFace | undefined,
  positions: Float32Array,
  normals: Float32Array,
): SurfaceFrame | undefined {
  if (!face || positions.length < 3) return undefined;
  try {
    const kind = face.kind(part);
    if (kind === PLANE) {
      const z: V3 = [normals[0], normals[1], normals[2]];
      const height = dot([positions[0], positions[1], positions[2]], z);
      // The origin is the world origin's foot on the plane, so faces in one plane share lines.
      return {
        kind: 'plane',
        origin: z.map((v) => v * height),
        x: perpendicular(z),
        z,
      };
    }
    if (kind === CYLINDER) {
      const axis = positions.length >= 9 ? fitAxis(positions, normals) : undefined;
      return axis
        ? { kind: 'cylinder', origin: axis[0], x: perpendicular(axis[1]), z: axis[1] }
        : undefined;
    }
    if (kind > CYLINDER && kind <= REVOLUTION) {
      const axis = face.axis(part);
      if (!axis) return undefined;
      const origin = [...axis.origin()] as V3;
      const z = [...axis.direction()] as V3;
      axis.free();
      return normalsMeet(positions, normals, origin, z)
        ? { kind: 'revolved', origin, x: perpendicular(z), z }
        : undefined;
    }
  } catch {
    // A face golf cannot describe is drawn with the grid across the body's axes.
  }
  return undefined;
}

/**
 * Whether the normal lines of a face's points pass through the axis: of up to 64 points spread over
 * the face, four in five within 5% of their distance from the origin. The averaged normals of a
 * mesh lean near the face's boundary, so not every point need pass.
 */
function normalsMeet(positions: Float32Array, normals: Float32Array, origin: V3, z: V3): boolean {
  const count = positions.length / 3;
  const step = Math.max(1, Math.floor(count / 64));
  let tried = 0;
  let met = 0;
  for (let k = 0; k < count; k += step) {
    const i = k * 3;
    const across = cross([normals[i], normals[i + 1], normals[i + 2]], z);
    const length = Math.hypot(...across);
    if (length < 1e-6) continue;
    const offset: V3 = [
      positions[i] - origin[0],
      positions[i + 1] - origin[1],
      positions[i + 2] - origin[2],
    ];
    tried += 1;
    if (Math.abs(dot(offset, across)) / length <= 0.05 * (1 + Math.hypot(...offset))) met += 1;
  }
  return tried > 0 && met >= 0.8 * tried;
}

/**
 * Each point's normal, with a cylinder's taken from its axis: the averaged normals of a cylinder's
 * long thin triangles lean round the axis, which shows as bands. The axis is fitted to the face's
 * own points and normals, so golf is not asked for each face. Other faces keep the averaged normals:
 * on a plane they are exact.
 */
function surfaceNormals(
  part: GolfPart,
  face: GolfFace | undefined,
  positions: Float32Array,
  averaged: Float32Array,
): Float32Array {
  if (face?.kind(part) !== CYLINDER || positions.length < 9) {
    return averaged;
  }
  const axis = fitAxis(positions, averaged);
  if (!axis) {
    return averaged;
  }
  const [origin, direction] = axis;
  const normals = new Float32Array(averaged);
  for (let i = 0; i < normals.length; i += 3) {
    const offset: V3 = [
      positions[i] - origin[0],
      positions[i + 1] - origin[1],
      positions[i + 2] - origin[2],
    ];
    // The radial direction: the offset without its part along the axis.
    const along = dot(offset, direction);
    const radial: V3 = [
      offset[0] - along * direction[0],
      offset[1] - along * direction[1],
      offset[2] - along * direction[2],
    ];
    const length = Math.hypot(...radial);
    if (length < ON_AXIS) {
      continue;
    }
    // Outward or inward, as the triangles face.
    const sign = dot(radial, [averaged[i], averaged[i + 1], averaged[i + 2]]) < 0 ? -1 : 1;
    normals.set(
      [(sign * radial[0]) / length, (sign * radial[1]) / length, (sign * radial[2]) / length],
      i,
    );
  }
  return normals;
}

/**
 * A cylinder's axis from its points and normals: the direction most nearly at right angles to every
 * normal, and the point nearest every normal's line. `undefined` when the normals do not fix it.
 */
function fitAxis(positions: Float32Array, normals: Float32Array): [V3, V3] | undefined {
  // M = sum of n n^T; the axis is its eigenvector with the smallest eigenvalue.
  const m = [0, 0, 0, 0, 0, 0, 0, 0, 0];
  for (let i = 0; i < normals.length; i += 3) {
    for (let r = 0; r < 3; r += 1) {
      for (let c = 0; c < 3; c += 1) {
        m[r * 3 + c] += normals[i + r] * normals[i + c];
      }
    }
  }
  // Power iteration on (trace I - M) finds that eigenvector.
  const trace = m[0] + m[4] + m[8];
  let d: V3 = [0.577, 0.577, 0.577];
  for (let k = 0; k < AXIS_ITERATIONS; k += 1) {
    const next: V3 = [0, 1, 2].map(
      (r) => trace * d[r] - (m[r * 3] * d[0] + m[r * 3 + 1] * d[1] + m[r * 3 + 2] * d[2]),
    ) as V3;
    const length = Math.hypot(...next);
    if (length < ON_AXIS) {
      return undefined;
    }
    d = [next[0] / length, next[1] / length, next[2] / length];
  }
  // The point: sum (I - n n^T)(c - p) = 0 across the normals' lines, held along the axis by d d^T.
  const a = [0, 0, 0, 0, 0, 0, 0, 0, 0];
  const b: V3 = [0, 0, 0];
  const mean: V3 = [0, 0, 0];
  const count = positions.length / 3;
  for (let i = 0; i < positions.length; i += 3) {
    const n: V3 = [normals[i], normals[i + 1], normals[i + 2]];
    const p: V3 = [positions[i], positions[i + 1], positions[i + 2]];
    for (let r = 0; r < 3; r += 1) {
      mean[r] += p[r] / count;
      for (let c = 0; c < 3; c += 1) {
        const value = (r === c ? 1 : 0) - n[r] * n[c];
        a[r * 3 + c] += value;
        b[r] += value * p[c];
      }
    }
  }
  const along = dot(mean, d);
  for (let r = 0; r < 3; r += 1) {
    for (let c = 0; c < 3; c += 1) {
      a[r * 3 + c] += d[r] * d[c];
    }
    b[r] += d[r] * along;
  }
  const origin = solve3(a, b);
  return origin ? [origin, d] : undefined;
}

/** The solution of a 3 by 3 system (rows of `a`), by Cramer's rule; `undefined` when singular. */
function solve3(a: number[], b: V3): V3 | undefined {
  const rows: V3[] = [
    [a[0], a[1], a[2]],
    [a[3], a[4], a[5]],
    [a[6], a[7], a[8]],
  ];
  const det = dot(rows[0], cross(rows[1], rows[2]));
  if (Math.abs(det) < ON_AXIS) {
    return undefined;
  }
  const columns = (k: number): V3[] =>
    rows.map((row, r) => row.map((v, c) => (c === k ? b[r] : v)) as V3);
  return [0, 1, 2].map((k) => {
    const m = columns(k);
    return dot(m[0], cross(m[1], m[2])) / det;
  }) as V3;
}

/** Power iteration steps for a cylinder's axis; it converges in a few for a cylinder's normals. */
const AXIS_ITERATIONS = 30;

/** A point this close to a face's axis, in mm, keeps its averaged normal. */
const ON_AXIS = 1e-9;

/** Each point's normal: the area-weighted mean of its triangles' normals. */
function pointNormals(positions: Float32Array, corners: number[]): Float32Array {
  const normals = new Float32Array(positions.length);
  for (let i = 0; i < corners.length; i += 3) {
    const [a, b, c] = [corners[i] * 3, corners[i + 1] * 3, corners[i + 2] * 3];
    const u = [0, 1, 2].map((k) => positions[b + k] - positions[a + k]);
    const v = [0, 1, 2].map((k) => positions[c + k] - positions[a + k]);
    const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    for (const p of [a, b, c]) {
      normals[p] += n[0];
      normals[p + 1] += n[1];
      normals[p + 2] += n[2];
    }
  }
  for (let p = 0; p < normals.length; p += 3) {
    const length = Math.hypot(normals[p], normals[p + 1], normals[p + 2]) || 1;
    normals[p] /= length;
    normals[p + 1] /= length;
    normals[p + 2] /= length;
  }
  return normals;
}

/** The part's CAD edges as polylines. `only` limits them to some edge ids. */
export function sampleEdges(
  part: GolfPart,
  chord: number,
  only?: Set<string>,
  angle = DEFAULT_ANGLE,
  scope?: BodyScope,
): EdgeLine[] {
  const out: EdgeLine[] = [];
  for (const edge of edgesOf(part, scope)) {
    const id = recordId(edge);
    if (only && !only.has(id)) {
      continue;
    }
    const n = sampleCount(edge.kind(part), edge.length(part), edge.radius(part), chord, angle);
    const points = new Float32Array((n + 1) * 3);
    for (let i = 0; i <= n; i += 1) {
      points.set(edge.point_at(part, i / n), i * 3);
    }
    const vertices = edge
      .vertices(part)
      .to_array()
      .map((v) => recordId(v));
    out.push({ id, points, vertices });
  }
  return out;
}
