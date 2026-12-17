// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
export const CUBE_HOME_ICON =
  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 11 12 2l10 9h-3v11h-5v-7h-4v7H5V11Z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="miter"/></svg>';

const icon = (paths: string) =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;

export const THEME_ICONS = {
  light: icon(
    '<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.93 4.93l1.42 1.42m11.3 11.3 1.42 1.42M2 12h2m16 0h2M4.93 19.07l1.42-1.42m11.3-11.3 1.42-1.42"/>',
  ),
  dark: icon('<path stroke-width="1.6" d="M20 15.5A8.5 8.5 0 0 1 8.5 4 8.5 8.5 0 1 0 20 15.5Z"/>'),
};

const box = '<path d="m12 3 9 5-9 5-9-5 9-5ZM3 8v8l9 5 9-5V8M12 13v8"/>';
const farEdges = '<path d="M3 16l9-5 9 5M12 3v8"/>';
export function nextEdgeDisplay(
  mode: 'visible' | 'hidden' | 'wireframe',
): 'visible' | 'hidden' | 'wireframe' {
  return mode === 'visible' ? 'hidden' : mode === 'hidden' ? 'wireframe' : 'visible';
}

export const EDGE_ICONS = {
  visible: icon(box),
  hidden: icon(
    `${box}<path stroke-width="1.5" stroke-linecap="butt" stroke-dasharray="2.5 2" d="M3 16l9-5m0 0 9 5M12 3v8"/>`,
  ),
  wireframe: icon(`<g stroke-width="1.3">${box}${farEdges}</g>`),
};
export const REFERENCE_ICON = icon(
  '<path d="M20 10c0 5-8 12-8 12S4 15 4 10a8 8 0 1 1 16 0Z"/><circle cx="12" cy="10" r="2"/>',
);
export const REFERENCE_KIND_ICONS = {
  point: icon('<circle cx="12" cy="12" r="3"/><path d="M12 2v4m0 12v4M2 12h4m12 0h4"/>'),
  axis: icon('<circle cx="12" cy="19" r="2"/><path d="M12 15V3m-3 3 3-3 3 3"/>'),
  plane: icon(
    '<path d="m3 12 9-5 9 5-9 5-9-5Z"/><circle cx="12" cy="12" r="1" fill="currentColor" stroke="none"/>',
  ),
};
export const SECTION_ICON = icon(
  '<path stroke-width="1.6" stroke-linecap="butt" stroke-dasharray="2.5 2" d="M10 3H3v18h7"/><path d="M12 1v22"/><path d="M14 3h7v18h-7"/>',
);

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
