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

/** Full weight inside the box or on the line, falling to zero at the edge of the padding. */
function weight(distance: number, pad: number): number {
  if (distance >= pad) return 0;
  if (distance <= 0) return 1;
  const t = 1 - distance / pad;
  return t * t * (3 - 2 * t);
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
    let previous: LeaderPlace | undefined;
    let previousCost = Infinity;
    let totalCost = 0;
    let candidates = 0;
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
        const dx = x - leader.x;
        const dy = y - leader.y;
        const len2 = dx * dx + dy * dy;
        let cost = k;
        for (const p of avoid) {
          const outside = Math.max(
            box.x - p.x,
            p.x - (box.x + box.width),
            box.y - p.y,
            p.y - (box.y + box.height),
          );
          cost += 10 * weight(outside, pad);
          if (len2 === 0 || pad === 0) continue;
          // Measure to the last 80% of the segment, including its ends.
          const px = p.x - leader.x;
          const py = p.y - leader.y;
          const u = Math.max(0.2, Math.min(1, (px * dx + py * dy) / len2));
          cost += 4 * weight(Math.hypot(px - u * dx, py - u * dy), pad);
        }
        totalCost += cost;
        candidates++;
        if (taken.some((other) => overlaps(other, box))) cost += 1000;
        if (key === leader.previous) {
          previous = { x, y, right, box, key };
          previousCost = cost;
        }
        if (!best || cost < bestCost) {
          bestCost = cost;
          best = { x, y, right, box, key };
        }
      }
    }
    // In a crowded view even the best places can differ by several points from frame to frame.
    // Scale the margin by the mean cost, excluding the fixed penalty for overlapping labels.
    if (previous) {
      const margin = Math.min(0.5 * (totalCost / candidates), 0.8 * previousCost);
      if (previousCost - bestCost <= Math.max(1, margin)) best = previous;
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
