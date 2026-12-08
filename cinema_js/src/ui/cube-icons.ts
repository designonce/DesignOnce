// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
export const CUBE_HOME_ICON =
  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 11 12 2l10 9h-3v11h-5v-7h-4v7H5V11Z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="miter"/></svg>';

export function cubeRollArrow(clockwise: boolean): string {
  const point = (radius: number, angle: number) =>
    [
      104 + radius * Math.cos((angle * Math.PI) / 180),
      104 + radius * Math.sin((angle * Math.PI) / 180),
    ].join(',');
  const hitPath = `M${point(93, 334)}A93 93 0 0 1 ${point(93, 360)}L${point(102, 360)}L${point(86, 370)}L${point(70, 360)}L${point(79, 360)}A79 79 0 0 0 ${point(79, 334)}Z`;
  const path = `M${point(91, 334)}A91 91 0 0 1 ${point(91, 360)}L${point(100, 360)}L${point(86, 370)}L${point(72, 360)}L${point(81, 360)}A81 81 0 0 0 ${point(81, 334)}Z`;
  const viewBox = clockwise ? '173 60 35 62' : '86 0 62 35';
  return `<svg viewBox="${viewBox}" aria-hidden="true"><g${clockwise ? '' : ' transform="matrix(0 -1 -1 0 208 208)"'}><path class="golf-roll-hit" d="${hitPath}" fill="transparent" stroke="transparent" stroke-width="12" stroke-linejoin="round"/><path class="golf-roll-shape" d="${path}" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="miter"/></g></svg>`;
}
