// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Vec3Like } from './views.ts';

type Orientation = { direction: Vec3Like; up: Vec3Like };
type Vector = [number, number, number];
type Basis = [Vector, Vector, Vector];

const dot = (a: Vec3Like, b: Vec3Like) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Vec3Like, b: Vec3Like): Vector => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const unit = (v: Vec3Like): Vector => {
  const length = Math.hypot(...v);
  return [v[0] / length, v[1] / length, v[2] / length];
};

/** Camera-to-world basis: right, up, backwards. Orthonormalise to avoid accumulated error. */
function basis(view: Orientation): Basis {
  const backwards = unit([-view.direction[0], -view.direction[1], -view.direction[2]]);
  const right = unit(cross(view.up, backwards));
  return [right, cross(backwards, right), backwards];
}

/** Apply the source's change since linking in its camera frame to the destination's original view. */
export function relativeOrientation(
  source: Orientation,
  sourceAtLink: Orientation,
  destinationAtLink: Orientation,
): { direction: Vector; up: Vector } {
  const current = basis(source);
  const original = basis(sourceAtLink);
  const destination = basis(destinationAtLink);
  // The columns of current * transpose(original) * destination.
  const rotate = (axis: Vector): Vector => {
    const inSource = original.map((column) => dot(column, axis));
    const component = (k: number) =>
      current[0][k] * inSource[0] + current[1][k] * inSource[1] + current[2][k] * inSource[2];
    return unit([component(0), component(1), component(2)]);
  };
  const rotated: Basis = [rotate(destination[0]), rotate(destination[1]), rotate(destination[2])];
  const backwards = rotated[2];
  const right = unit(cross(rotated[1], backwards));
  return { direction: [-backwards[0], -backwards[1], -backwards[2]], up: cross(backwards, right) };
}
