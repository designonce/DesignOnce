// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ruler's layout (the `ruler` and `rulerUnit` options): Cinema's `ruler_layout`
// (Cinema's `camera_motion/src/layout.rs`) for golf models, whose unit is the millimetre. A
// bar in the bottom left corner, at most 160 CSS px long, of a round length: 1, 2 or 5 times a
// power of ten in the chosen unit, with a tick at each end and nine between.

export type RulerUnit = 'mm' | 'cm' | 'm' | 'in';

const LEFT = 16;
const BOTTOM = 24;
const MAX = 160;
const MIN = 32;
const MARGIN = 32;
/** Millimetres in one of each unit. */
const UNIT_MM: Record<RulerUnit, number> = { mm: 1, cm: 10, m: 1000, in: 25.4 };

export type RulerLayout = {
  /** The length shown, in `unit`. */
  value: number;
  unit: RulerUnit;
  /** The bar's start and end, in CSS px from the viewer's top left. */
  start: [number, number];
  end: [number, number];
  endTick: number;
  minorTick: number;
  minorTicks: number;
};

/** The largest of 1, 2, 5 and 10 times a power of ten at or below `limit`. */
function niceBelow(limit: number): number | null {
  if (!Number.isFinite(limit) || limit <= 0) return null;
  const decade = 10 ** Math.floor(Math.log10(limit));
  return [10, 5, 2, 1].map((n) => n * decade).find((n) => n <= limit) ?? null;
}

/**
 * The ruler for a viewer `width` × `height` CSS px whose camera is `cameraHeight` mm high; `null`
 * where the viewer is too small or the camera has no size.
 */
export function rulerLayout(
  unit: RulerUnit,
  cameraHeight: number,
  width: number,
  height: number,
): RulerLayout | null {
  const budget = Math.min(width - MARGIN, MAX);
  if (budget < MIN || height <= 0 || !(cameraHeight > 0)) return null;
  const mmPerPx = cameraHeight / height;
  const value = niceBelow((budget * mmPerPx) / UNIT_MM[unit]);
  if (value === null) return null;
  const length = (value * UNIT_MM[unit]) / mmPerPx;
  const y = height - BOTTOM;
  return {
    value,
    unit,
    start: [LEFT, y],
    end: [LEFT + length, y],
    endTick: 8,
    minorTick: 4,
    minorTicks: 9,
  };
}

/** The ruler's label: its length and unit, with no more digits than it needs. */
export function rulerLabel(layout: RulerLayout): string {
  return `${Number(layout.value.toPrecision(6))} ${layout.unit}`;
}
