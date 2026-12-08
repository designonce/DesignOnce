// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Keyframe animation of styles (Cinema's `animation`): keyframes at times from 0 to 1, sampled once
// a frame. Numbers (opacity, stroke width), triples (position, rotation) and colours ease between
// the keyframes either side; other values change when a keyframe is passed.

import { invalid } from '../core/errors.ts';

export type Keyframe = { at: number } & Record<string, unknown>;

const HEX = /^#[0-9a-f]{6}$/i;

const mixColour = (a: string, b: string, t: number) => {
  const pa = [1, 3, 5].map((i) => Number.parseInt(a.slice(i, i + 2), 16));
  const pb = [1, 3, 5].map((i) => Number.parseInt(b.slice(i, i + 2), 16));
  return `#${pa
    .map((x, k) =>
      Math.round(x + (pb[k] - x) * t)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`;
};

function mix(a: unknown, b: unknown, t: number): unknown {
  if (typeof a === 'number' && typeof b === 'number') return a + (b - a) * t;
  if (typeof a === 'string' && typeof b === 'string' && HEX.test(a) && HEX.test(b)) {
    return mixColour(a, b, t);
  }
  if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) {
    return a.map((x, i) => mix(x, b[i], t));
  }
  return t < 1 ? a : b;
}

/** Checks keyframes: two or more, in order of `at`, from 0 to 1. */
export function checkKeyframes(frames: readonly Keyframe[]): Keyframe[] {
  if (!Array.isArray(frames) || frames.length < 2) {
    throw invalid('animate', 'needs two or more keyframes');
  }
  let last = -1;
  for (const [i, f] of frames.entries()) {
    if (typeof f?.at !== 'number' || !(f.at >= 0 && f.at <= 1) || f.at < last) {
      throw invalid(`animate[${i}].at`, 'needs a time from 0 to 1, in order');
    }
    last = f.at;
  }
  return [...frames];
}

/**
 * The styles at time `t` (0 to 1): each option named in any keyframe, eased between the keyframes
 * either side that name it; before the first that does, its first value.
 */
export function sampleKeyframes(frames: readonly Keyframe[], t: number): Record<string, unknown> {
  const keys = new Set(frames.flatMap((f) => Object.keys(f).filter((k) => k !== 'at')));
  const out: Record<string, unknown> = {};
  for (const key of keys) {
    const named = frames.filter((f) => key in f);
    const after = named.findIndex((f) => f.at >= t);
    if (after <= 0) {
      out[key] = (after === 0 ? named[0] : named[named.length - 1])[key];
      continue;
    }
    const a = named[after - 1];
    const b = named[after];
    const span = b.at - a.at;
    out[key] = mix(a[key], b[key], span > 0 ? (t - a.at) / span : 1);
  }
  return out;
}
