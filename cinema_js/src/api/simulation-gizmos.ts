// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from '../core/errors.ts';
import type { Point3, Shape, ShapeStyle } from '../core/shapes.ts';
import { cross, normalize } from '../core/vec3.ts';
import type { SimulationFrame } from './simulation.ts';

export type SimulationGizmoOptions = {
  joints?: boolean;
  loads?: boolean;
  /** Joint gizmo size in CAD millimetres. */
  sizeMm?: number;
  selected?: string;
  forceFullScaleN?: number;
  torqueFullScaleNm?: number;
  maxLoadLengthMm?: number;
};

function cone(tip: Point3, base: Point3, radius: number, style: ShapeStyle): Shape[] {
  const axis = normalize(tip.map((x, i) => x - base[i]));
  const reference = Math.abs(axis[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0];
  const u = normalize(cross(axis, reference));
  const v = normalize(cross(axis, u));
  const rim = Array.from({ length: 16 }, (_, index): Point3 => {
    const angle = (2 * Math.PI * index) / 16;
    return base.map(
      (x, i) => x + (u[i] * Math.cos(angle) + v[i] * Math.sin(angle)) * radius,
    ) as Point3;
  });
  const sides: Shape[] = rim.map((point, index) => ({
    type: 'polygon',
    points: [tip, point, rim[(index + 1) % rim.length]],
    style,
  }));
  return [...sides, { type: 'polygon', points: rim, style }];
}

/** Joint axes and signed motor loads in world coordinates, suitable for viewer.setOverlay. */
export function simulationGizmoShapes(
  frame: SimulationFrame,
  options: SimulationGizmoOptions = {},
): Shape[] {
  const size = options.sizeMm ?? 20;
  if (!Number.isFinite(size) || size <= 0)
    throw invalid('simulation.gizmos', 'sizeMm must be positive');
  const forceFullScale = options.forceFullScaleN ?? 10;
  const torqueFullScale = options.torqueFullScaleNm ?? 10;
  const maxLength = options.maxLoadLengthMm ?? 60;
  if (
    ![forceFullScale, torqueFullScale, maxLength].every(
      (value) => Number.isFinite(value) && value > 0,
    )
  )
    throw invalid('simulation.gizmos', 'load full scales and maximum length must be positive');
  const shapes: Shape[] = [];
  for (const joint of frame.joints) {
    if (!joint.anchor_mm || !joint.axis) continue;
    const origin = joint.anchor_mm;
    const axis = joint.axis;
    const reference = Math.abs(axis[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0];
    const u = normalize(cross(axis, reference));
    const v = normalize(cross(axis, u));
    const point = (distance: number): Point3 =>
      origin.map((x, i) => x + axis[i] * distance) as Point3;
    const ring = (radius: number, sweep: number): Point3[] =>
      Array.from({ length: 33 }, (_, index) => {
        const angle = (sweep * index) / 32;
        return [
          origin[0] + radius * (u[0] * Math.cos(angle) + v[0] * Math.sin(angle)),
          origin[1] + radius * (u[1] * Math.cos(angle) + v[1] * Math.sin(angle)),
          origin[2] + radius * (u[2] * Math.cos(angle) + v[2] * Math.sin(angle)),
        ];
      });
    if (options.joints ?? true) {
      const style = {
        color: options.selected === joint.name ? '#ffcc75' : '#66c8ff',
        width: 2,
        depth: 'front' as const,
      };
      shapes.push({
        type: 'line',
        points: [point(-size / 2), point(size / 2)],
        arrows: 'both',
        style,
      });
      if (joint.kind === 'revolute')
        shapes.push({ type: 'line', points: ring(size / 2, 2 * Math.PI), style });
      else shapes.push({ type: 'point', position: origin, diameter: 7, style });
    }
    if ((options.loads ?? true) && joint.motor_effort != null && joint.motor_effort !== 0) {
      const effort = joint.motor_effort;
      const fullScale = joint.kind === 'prismatic' ? forceFullScale : torqueFullScale;
      const fraction = Math.min(1, Math.abs(effort) / fullScale);
      const lengthFraction =
        fraction <= 0.001
          ? (0.01 * fraction) / 0.001
          : fraction < 0.01
            ? 0.01 + (0.24 * (fraction - 0.001)) / 0.009
            : 0.25 + (0.75 * (fraction - 0.01)) / 0.99;
      const length = maxLength * lengthFraction;
      const direction = Math.sign(effort);
      const headLength = Math.min(length / 4, size * 0.3);
      const style = {
        color: joint.kind === 'revolute' ? '#5a9bff' : '#f59b55',
        width: 3,
        depth: 'front' as const,
      };
      const heads = joint.kind === 'revolute' ? 2 : 1;
      shapes.push({
        type: 'line',
        points: [origin, point(direction * (length - heads * headLength))],
        style,
      });
      for (let head = 0; head < heads; head++) {
        const end = point(direction * (length - head * headLength));
        const base = point(direction * (length - (head + 1) * headLength));
        shapes.push(...cone(end, base, headLength * 0.45, style));
      }
      if (joint.kind === 'revolute') {
        const sweep = direction * Math.PI * 1.5;
        const points = ring(size * 0.8, sweep);
        const tip = points[points.length - 1];
        const tangent = u.map(
          (x, i) => direction * (-x * Math.sin(sweep) + v[i] * Math.cos(sweep)),
        );
        const base = tip.map((x, i) => x - tangent[i] * size * 0.2) as Point3;
        points.splice(-2, 2, base);
        shapes.push({ type: 'line', points, style });
        shapes.push(...cone(tip, base, size * 0.09, style));
      }
    }
  }
  return shapes;
}
