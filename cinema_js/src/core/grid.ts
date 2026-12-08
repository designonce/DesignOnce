// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ground grid's layout (the `grid` option), as Cinema's Bevy grid laid it out at the tag
// `bevy-web-last` (`camera_motion/src/layout.rs` `grid_layout`, `viewer_controls/src/grid_c.rs`):
// a plane through world zero, XY for Z up and XZ for Y up, with lines a round distance apart.

/** The least distance between two grid lines, in CSS px. */
export const MIN_GRID_CSS_PX = 40;
/** The widths of the minor lines and of the major lines and axes, in CSS px. */
export const GRID_LINE_CSS_PX = 1;
export const GRID_MAJOR_CSS_PX = 1.5;
/** A major line every this many lines. */
export const GRID_MAJOR_EVERY = 10;

type Vec3 = [number, number, number];

/** The grid's plane: its normal and its two axes, with the axes' colours as sRGB hex. */
export type GridPlane = {
  normal: Vec3;
  u: Vec3;
  v: Vec3;
  uColor: string;
  vColor: string;
};

/** The colours of the X, Y and Z axes on the grid. */
export const GRID_AXIS_COLORS = { x: '#d94848', y: '#398b49', z: '#427bc4' } as const;
/** The colours of the minor and major lines. */
export const GRID_MINOR_COLOR = '#808080';
export const GRID_MAJOR_COLOR = '#606060';
/** How opaque the minor and major lines and the axes are, before the fades. */
export const GRID_MINOR_OPACITY = 0.25;
export const GRID_MAJOR_OPACITY = 0.5;

/** The ground plane for an up axis: XY for Z up, XZ for Y up. */
export function gridPlane(upAxis: 'z' | 'y'): GridPlane {
  return upAxis === 'z'
    ? {
        normal: [0, 0, 1],
        u: [1, 0, 0],
        v: [0, 1, 0],
        uColor: GRID_AXIS_COLORS.x,
        vColor: GRID_AXIS_COLORS.y,
      }
    : {
        normal: [0, 1, 0],
        u: [1, 0, 0],
        v: [0, 0, 1],
        uColor: GRID_AXIS_COLORS.x,
        vColor: GRID_AXIS_COLORS.z,
      };
}

/**
 * The distance between grid lines, in mm, for a camera `cameraHeight` mm high in a view
 * `cssHeight` CSS px high: the smallest 1, 2 or 5 times a power of ten that is at least 40 CSS px
 * on the target plane; `null` when the camera or view has no size.
 */
export function gridSpacing(cameraHeight: number, cssHeight: number): number | null {
  if (!(cssHeight > 0) || !(cameraHeight > 0) || !Number.isFinite(cameraHeight)) return null;
  const limit = (MIN_GRID_CSS_PX * cameraHeight) / cssHeight;
  if (!Number.isFinite(limit) || limit <= 0) return null;
  const decade = 10 ** Math.floor(Math.log10(limit));
  return [1, 2, 5, 10].map((n) => n * decade).find((n) => n >= limit) ?? null;
}
