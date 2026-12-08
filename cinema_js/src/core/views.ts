// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Three numbers, as the camera math takes and gives them. */
export type Vec3Like = readonly [number, number, number];

/** An axis-aligned box. */
export type Box = { min: Vec3Like; max: Vec3Like };

/** The centre of a box. */
export function boxCenter(box: Box): [number, number, number] {
  return [0, 1, 2].map((i) => (box.min[i] + box.max[i]) / 2) as [number, number, number];
}

/** Cinema's 27 view names, in the order of Cinema's `ViewName::NAMES` (its `api_schema` crate). */
export const VIEW_NAMES = [
  'front',
  'back',
  'top',
  'bottom',
  'left',
  'right',
  'front-top',
  'front-bottom',
  'front-left',
  'front-right',
  'back-top',
  'back-bottom',
  'back-left',
  'back-right',
  'top-left',
  'top-right',
  'bottom-left',
  'bottom-right',
  'front-top-left',
  'front-top-right',
  'front-bottom-left',
  'front-bottom-right',
  'back-top-left',
  'back-top-right',
  'back-bottom-left',
  'back-bottom-right',
  'iso',
] as const;

/** One of Cinema's view names. */
export type ViewName = (typeof VIEW_NAMES)[number];
