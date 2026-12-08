// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Motion smoothing, as experiment-JS's controls and viewer have it. Orbit, roll and wheel input
// reach the camera a share at a time: each frame covers 1 - e^(-dt / timeConstant) of what is left,
// so the view eases after the pointer and runs on a little after release. Pans follow the pointer
// exactly. The view cube's and home button's moves are animated over a time, eased in and out.

import type { CameraState } from './camera.ts';
import { cross, dot, normalize } from './vec3.ts';

export type MotionSmoothing = 'none' | 'light' | 'full';

/** Each level's time constant for input, and the length of the controls' animated moves, in ms. */
export const SMOOTHING: Record<
  MotionSmoothing,
  { timeConstant: number; viewMs: number; rollMs: number }
> = {
  none: { timeConstant: 0, viewMs: 0, rollMs: 0 },
  light: { timeConstant: 20, viewMs: 300, rollMs: 150 },
  // experiment-JS's: `1 - exp(-dt / 0.045)`, `flyTo` 550 ms, `roll` 250 ms.
  full: { timeConstant: 45, viewMs: 550, rollMs: 250 },
};

/** The share of what is left to cover in `dt` ms; a frame counts as at most 50 ms. */
export function catchUp(dt: number, timeConstant: number): number {
  if (timeConstant <= 0) {
    return 1;
  }
  return 1 - Math.exp(-Math.min(Math.max(dt, 0), 50) / timeConstant);
}

/** Eased in and out: 3t^2 - 2t^3. */
export const smoothstep = (t: number) => {
  const c = Math.min(1, Math.max(0, t));
  return c * c * (3 - 2 * c);
};

/**
 * The view a share `t` of the way from `from` to `to`: the view turned by that share of the
 * shortest rotation between them, the target moved in a straight line, and the height changed by
 * the same ratio at each step.
 */
export function interpolateView(from: CameraState, to: CameraState, t: number): CameraState {
  const a = basis(from);
  const b = basis(to);
  // The rotation that takes a's axes to b's: R = B A^T, as a quaternion, then its axis and angle.
  const r = (i: number, j: number) => b[0][i] * a[0][j] + b[1][i] * a[1][j] + b[2][i] * a[2][j];
  const [w, x, y, z] = quaternion(r);
  const half = Math.acos(Math.min(1, Math.abs(w)));
  const sign = w < 0 ? -1 : 1;
  const s = Math.sin(half);
  const axis: V3 = s > 1e-12 ? [(sign * x) / s, (sign * y) / s, (sign * z) / s] : [0, 0, 1];
  const angle = 2 * half * t;
  const target = from.target.map((v, i) => v + (to.target[i] - v) * t) as V3;
  const height = from.height * (to.height / from.height) ** t;
  if (to.projection === 'perspective' && from.projection === 'perspective') {
    const distance =
      (from.distance as number) * ((to.distance as number) / (from.distance as number)) ** t;
    const fov = (from.fov as number) + ((to.fov as number) - (from.fov as number)) * t;
    return {
      ...to,
      direction: rotate(a[2], axis, angle),
      up: rotate(a[1], axis, angle),
      target,
      distance,
      fov,
      height: 2 * distance * Math.tan((fov * Math.PI) / 360),
    };
  }
  return {
    direction: rotate(a[2], axis, angle),
    up: rotate(a[1], axis, angle),
    target,
    height,
  };
}

type V3 = [number, number, number];

/** The view's right, up and direction, at right angles to each other. */
function basis(state: CameraState): [V3, V3, V3] {
  const d = normalize(state.direction);
  const along = dot(state.up, d);
  const u = normalize(state.up.map((v, i) => v - along * d[i]));
  const right = cross(d, u);
  return [right, u, d];
}

/** A rotation matrix, given as a function of row and column, as a unit quaternion (w, x, y, z). */
function quaternion(m: (i: number, j: number) => number): [number, number, number, number] {
  const trace = m(0, 0) + m(1, 1) + m(2, 2);
  if (trace > 0) {
    const s = Math.sqrt(trace + 1) * 2;
    return [s / 4, (m(2, 1) - m(1, 2)) / s, (m(0, 2) - m(2, 0)) / s, (m(1, 0) - m(0, 1)) / s];
  }
  if (m(0, 0) > m(1, 1) && m(0, 0) > m(2, 2)) {
    const s = Math.sqrt(1 + m(0, 0) - m(1, 1) - m(2, 2)) * 2;
    return [(m(2, 1) - m(1, 2)) / s, s / 4, (m(0, 1) + m(1, 0)) / s, (m(0, 2) + m(2, 0)) / s];
  }
  if (m(1, 1) > m(2, 2)) {
    const s = Math.sqrt(1 + m(1, 1) - m(0, 0) - m(2, 2)) * 2;
    return [(m(0, 2) - m(2, 0)) / s, (m(0, 1) + m(1, 0)) / s, s / 4, (m(1, 2) + m(2, 1)) / s];
  }
  const s = Math.sqrt(1 + m(2, 2) - m(0, 0) - m(1, 1)) * 2;
  return [(m(1, 0) - m(0, 1)) / s, (m(0, 2) + m(2, 0)) / s, (m(1, 2) + m(2, 1)) / s, s / 4];
}

/** `v` turned by `angle` radians about the unit `axis` (Rodrigues' formula). */
function rotate(v: V3, axis: V3, angle: number): V3 {
  const c = Math.cos(angle);
  const s = Math.sin(angle);
  const k = cross(axis, v);
  const d = dot(axis, v) * (1 - c);
  return [0, 1, 2].map((i) => v[i] * c + k[i] * s + axis[i] * d) as V3;
}
