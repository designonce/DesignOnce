// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from '../core/errors.ts';

/** A text box in the caller's CSS-pixel coordinate system. */
export type LeaderBox = { x: number; y: number; width: number; height: number };
/** An anchor and its measured text size; `previous` is the last returned key. */
export type LeaderInput = {
  x: number;
  y: number;
  width: number;
  height: number;
  previous?: string;
};
export type LeaderLayoutOptions = {
  bounds: LeaderBox;
  avoid?: readonly { x: number; y: number }[];
  taken?: readonly LeaderBox[];
  unit?: number;
  pad?: number;
};
/** `x, y` starts the shoulder; the box covers the full shoulder and text. */
export type LeaderPlace = { x: number; y: number; right: boolean; box: LeaderBox; key: string };

const DIRECTIONS = [
  [1, -1],
  [-1, -1],
  [1, 1],
  [-1, 1],
] as const;
const RUNS = [1.6, 2.4, 3.2, 4.2, 5.4] as const;

function size(value: number, where: string): void {
  if (!Number.isFinite(value) || value < 0)
    throw invalid(where, 'needs a finite, nonnegative size');
}

function overlaps(a: LeaderBox, b: LeaderBox): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

/** Place ordered leaders without changing the inputs, obstacles or prior choices. */
export function layoutLeaders(
  leaders: readonly LeaderInput[],
  options: LeaderLayoutOptions,
): LeaderPlace[] {
  size(options.bounds.width, 'layoutLeaders.bounds.width');
  size(options.bounds.height, 'layoutLeaders.bounds.height');
  const unit = options.unit ?? 25;
  const pad = options.pad ?? unit / 4;
  size(unit, 'layoutLeaders.unit');
  size(pad, 'layoutLeaders.pad');
  const bounds = options.bounds;
  const avoid = options.avoid ?? [];
  const taken = [...(options.taken ?? [])];
  const places: LeaderPlace[] = [];
  for (const leader of leaders) {
    size(leader.width, 'layoutLeaders.width');
    size(leader.height, 'layoutLeaders.height');
    let best: LeaderPlace | undefined;
    let bestCost = Infinity;
    for (const [sx, sy] of DIRECTIONS) {
      for (const k of RUNS) {
        const run = unit * k;
        const x = leader.x + sx * run;
        const y = leader.y + sy * run;
        const right = sx > 0;
        const box = {
          x: right ? x : x - leader.width,
          y: y - leader.height,
          width: leader.width,
          height: leader.height,
        };
        if (
          box.x < bounds.x ||
          box.x + box.width > bounds.x + bounds.width ||
          box.y < bounds.y ||
          box.y + box.height > bounds.y + bounds.height
        ) {
          continue;
        }
        const key = `${sx},${sy},${k}`;
        const covered = avoid.filter(
          (p) =>
            p.x > box.x - pad &&
            p.x < box.x + box.width + pad &&
            p.y > box.y - pad &&
            p.y < box.y + box.height + pad,
        ).length;
        const dx = x - leader.x;
        const dy = y - leader.y;
        const len2 = dx * dx + dy * dy;
        const crossed = avoid.filter((p) => {
          // A zero-length line has no segment to cover a point.
          if (len2 === 0) return false;
          const u = ((p.x - leader.x) * dx + (p.y - leader.y) * dy) / len2;
          if (u < 0.2 || u > 1) return false;
          return Math.hypot(leader.x + u * dx - p.x, leader.y + u * dy - p.y) < pad;
        }).length;
        const cost =
          covered * 10 +
          crossed * 4 +
          (taken.some((other) => overlaps(other, box)) ? 1000 : 0) +
          k -
          (key === leader.previous ? 3 : 0);
        if (!best || cost < bestCost) {
          bestCost = cost;
          best = { x, y, right, box, key };
        }
      }
    }
    const place = best ?? {
      x: leader.x + unit * RUNS[0],
      y: leader.y - unit * RUNS[0],
      right: true,
      box: {
        x: leader.x + unit * RUNS[0],
        y: leader.y - unit * RUNS[0] - leader.height,
        width: leader.width,
        height: leader.height,
      },
      key: '',
    };
    places.push(place);
    taken.push(place.box);
  }
  return places;
}
