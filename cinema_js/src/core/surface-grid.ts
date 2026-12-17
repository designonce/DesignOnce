// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The surface grid look (the `surfaceGrid` option): every face drawn as lines a fixed distance
// apart along the face's own surface, as a CAD program's wireframe draws them, with no shading.
// This file checks the option; render/surface-grid.ts draws it.

import { invalid } from './errors.ts';

/** The `surfaceGrid` option as a page gives it. Every key is optional. */
export type SurfaceGridOptions = {
  /** The distance between lines along each surface, in mm. */
  spacing?: number;
  /** The colour of the lines and the CAD edges; the active theme's edge colour by default. */
  color?: string;
  /** How bright lines behind a surface are, from 0 (not drawn) to 1 (as bright as the rest). */
  dim?: number;
  /** The width of the lines in CSS pixels. */
  width?: number;
  /**
   * Whether a hovered or selected face also gets the translucent fill of the other looks, under
   * its lines drawn in the hover or selected colour.
   */
  highlightFill?: boolean;
  /** Accepted for older looks; section gizmos use the plane reference style in either look. */
  handleStyle?: 'solid' | 'outline';
};

/** The look as the scene draws it: every key set, its colour as `#rrggbb`. */
export type SurfaceGridLook = Required<SurfaceGridOptions>;

/** The defaults other than line colour; the viewer takes that colour from its theme. */
const GRID_DEFAULTS = {
  spacing: 5,
  dim: 0.35,
  width: 1.25,
  highlightFill: true,
  handleStyle: 'solid' as const,
};

/** Fills in the numeric defaults and the line colour supplied for the active theme. */
export function resolveSurfaceGrid(grid: SurfaceGridOptions, themeColor: string): SurfaceGridLook {
  return { ...GRID_DEFAULTS, ...grid, color: grid.color ?? themeColor };
}

const KEYS = ['spacing', 'color', 'dim', 'width', 'highlightFill', 'handleStyle'];

/** Checks the `surfaceGrid` option: `null` (off) or an object of `SurfaceGridOptions`. */
export function checkSurfaceGrid(value: unknown): SurfaceGridOptions | null {
  if (value === null) return null;
  if (typeof value !== 'object' || Array.isArray(value)) {
    throw invalid('surfaceGrid', `needs null or an object, not ${JSON.stringify(value)}`);
  }
  const options = value as Record<string, unknown>;
  for (const key of Object.keys(options)) {
    if (!KEYS.includes(key)) throw invalid(`surfaceGrid.${key}`, 'is not an option');
  }
  const positive = (key: string) => {
    const v = options[key];
    if (v !== undefined && !(typeof v === 'number' && Number.isFinite(v) && v > 0)) {
      throw invalid(`surfaceGrid.${key}`, `needs a number above 0, not ${JSON.stringify(v)}`);
    }
  };
  positive('spacing');
  positive('width');
  const dim = options.dim;
  if (dim !== undefined && !(typeof dim === 'number' && dim >= 0 && dim <= 1)) {
    throw invalid('surfaceGrid.dim', `needs a number from 0 to 1, not ${JSON.stringify(dim)}`);
  }
  const fill = options.highlightFill;
  if (fill !== undefined && typeof fill !== 'boolean') {
    throw invalid('surfaceGrid.highlightFill', `needs true or false, not ${JSON.stringify(fill)}`);
  }
  if (
    options.handleStyle !== undefined &&
    !['solid', 'outline'].includes(options.handleStyle as string)
  ) {
    throw invalid(
      'surfaceGrid.handleStyle',
      `needs solid or outline, not ${JSON.stringify(options.handleStyle)}`,
    );
  }
  if (options.color !== undefined && typeof options.color !== 'string') {
    throw invalid('surfaceGrid.color', `needs a CSS colour, not ${JSON.stringify(options.color)}`);
  }
  return Object.freeze({ ...options }) as SurfaceGridOptions;
}

/** A unit vector at right angles to `z`. */
export function perpendicular(z: readonly number[]): number[] {
  const [x, y, w] = z;
  // Cross with the world axis least along z.
  const a = Math.abs(x) < 0.9 ? [1, 0, 0] : [0, 1, 0];
  const c = [y * a[2] - w * a[1], w * a[0] - x * a[2], x * a[1] - y * a[0]];
  const length = Math.hypot(c[0], c[1], c[2]) || 1;
  return c.map((v) => v / length);
}
