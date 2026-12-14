// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { cross, dot } from './vec3.ts';
import type { Box } from './views.ts';

export function boxCentre(box: Box): number[] {
  return box.min.map((v, i) => (v + box.max[i]) / 2);
}

export function projectToPlane(point: readonly number[], plane: readonly number[]): number[] {
  const distance = plane[3] - dot(point, plane);
  return point.map((v, i) => v + plane[i] * distance);
}

/** Offset in millimetres from the box centre, including a plane outside the box. */
export function sectionRange(
  plane: readonly number[],
  box: Box,
): { min: number; max: number; value: number } {
  const centre = boxCentre(box);
  const radius = box.max.reduce(
    (sum, v, i) => sum + (Math.abs(plane[i]) * (v - box.min[i])) / 2,
    0,
  );
  const value = plane[3] - dot(centre, plane);
  return { min: Math.min(-radius, value), max: Math.max(radius, value), value };
}

/** Panel angles relative to the last selected positive base axis. */
export class SectionAngles {
  axis = 2;
  tilt = 0;
  turn = 0;
  flip = false;

  private basis(): number[][] {
    const base = [0, 0, 0];
    base[this.axis] = 1;
    const u = [0, 0, 0];
    u[(this.axis + 1) % 3] = 1;
    return [base, u, cross(base, u)];
  }

  normal(): number[] {
    const [base, u, v] = this.basis();
    const tilt = (this.tilt * Math.PI) / 180,
      turn = (this.turn * Math.PI) / 180;
    return base.map(
      (b, i) =>
        (b * Math.cos(tilt) + (u[i] * Math.cos(turn) + v[i] * Math.sin(turn)) * Math.sin(tilt)) *
        (this.flip ? -1 : 1),
    );
  }

  read(normal: readonly number[]): void {
    const [base, u, v] = this.basis();
    const n = normal.slice(0, 3).map((x) => x * (this.flip ? -1 : 1));
    this.tilt = (Math.acos(Math.max(-1, Math.min(1, dot(n, base)))) * 180) / Math.PI;
    if (Math.hypot(dot(n, u), dot(n, v)) > 1e-8)
      this.turn = ((Math.atan2(dot(n, v), dot(n, u)) * 180) / Math.PI + 360) % 360;
  }

  choose(axis: number): void {
    this.axis = axis;
    this.tilt = 0;
    this.turn = 0;
    this.flip = false;
  }
}
