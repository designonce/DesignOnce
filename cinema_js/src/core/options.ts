// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { BindingOverrides } from './binding-types.ts';
import { invalid } from './errors.ts';
import { checkSurfaceGrid, type SurfaceGridOptions } from './surface-grid.ts';

export type ViewerConfiguration = Partial<ViewerOptions> & { bindings?: BindingOverrides };

/** The viewer's options (DESIGN.md §5.8). Each is also a property of the viewer. */
export type ViewerOptions = {
  kernel: 'worker' | 'page';
  /** Kernel files' directory; set only at creation. Defaults to the matching CDN package or beside cinema.js. */
  assets: Readonly<{ kernelBaseUrl: string }> | undefined;
  /**
   * Whether the kernel reads a transfer file as soon as it is drawn, so the first request, such as
   * a measurement, does not wait for it; false leaves the golf WASM unloaded until a request.
   */
  preloadKernel: boolean;
  /** Use colours from a model file for parts, bodies and faces; false draws them in default grey. */
  modelColours: boolean;
  controls: boolean;
  orbitSensitivity: number;
  /**
   * What an orbit turns about: `auto` uses the box centre when its bounding sphere fits on screen,
   * otherwise the point at the middle of the view. Its choice stays until a pan, zoom, camera set
   * or bounds change. `modelCenter` uses the box centre unless a model press selects a point
   * through `modelClickPivot` A missed centre ray uses the box centre.
   */
  orbitPivot: 'auto' | 'viewCenter' | 'modelCenter';
  /** An orbit that starts with a press on the model turns about the point pressed. */
  modelClickPivot: boolean;
  zoomToCursor: boolean;
  /** How input and the controls' moves are eased: not at all, a little, or as experiment-JS does. */
  motionSmoothing: 'none' | 'light' | 'full';
  spin: boolean;
  minHeight: number;
  maxHeight: number;
  /** The least share of the view's area the model covers when zoomed out furthest; 0 for none. */
  zoomOutLimit: number;
  /** How many viewport widths and heights the model can be panned within; 0 for no limit. */
  panLimit: number;
  navigationAnimation: number;
  upAxis: 'z' | 'y';
  viewCube: boolean;
  motionGizmo: boolean;
  measure: boolean;
  /**
   * The Section button's section draws its plane: a flat, see-through surface at the cut that
   * fades out with distance from the model's cross-section. False draws the cut without a plane.
   */
  sectionPlane: boolean;
  assemblyTree: boolean;
  /** Show selection group buttons. Groups remain available through code and keys. */
  groupDots: boolean;
  /** Show the viewer's mouse pointer, including over its tools. Input is unchanged when false. */
  cursor: boolean;
  /**
   * A click selects the face under the cursor, and a click off the model clears the selection.
   * Shift and click adds the face or removes it. A left drag draws a box and selects every face that is fully
   * inside it, visible faces only by default; Shift adds them. Escape clears.
   */
  selectOnClick: boolean;
  /** A selection box includes hidden faces fully inside it, but not cut-away or invisible faces. */
  xraySelect: boolean;
  /** A selection box includes faces it touches, instead of only fully enclosed faces. */
  inclusiveSelect: boolean;
  /**
   * A grid on the ground plane through world zero (XY for Z up, XZ for Y up), with lines a round
   * distance apart (1, 2 or 5 times a power of ten, at least 40 CSS px) and a major line every
   * ten. It shows only in the live view: not in captures, picks or framing.
   */
  grid: boolean;
  ruler: boolean;
  rulerUnit: 'mm' | 'cm' | 'm' | 'in';
  theme: 'auto' | 'light' | 'dark';
  /**
   * The colour behind the models in both looks; the theme's when empty. `transparent` shows the
   * page behind the canvas, and needs the option when the viewer is made.
   */
  background: string;
  /**
   * Draws every face as lines a fixed distance apart along its own surface, on a plain background,
   * as a CAD program's wireframe does; `null` (the default) draws shaded surfaces. Lines behind
   * surfaces show fainter, and the outline of curved faces and the CAD edges in full. Every key is
   * optional; the line colour follows the theme unless specified. Section gizmos use the same
   * normal arrow and rotation rings as plane references in either look.
   */
  surfaceGrid: SurfaceGridOptions | null;
  /**
   * The colour of everything selected in each named group: faces, their lines and contours,
   * edges, marks, caps and instance or node outlines. Unnamed groups keep each look's colours.
   */
  selectedColors: GroupColors;
  /**
   * The colour under the pointer on faces, caps and grid lines, and the box preview.
   * Without an explicit selected colour, selected items retain their
   * existing look-specific colours derived from this highlight colour.
   */
  highlightColors: GroupColors;
};

/** A colour for each selection group named, as a CSS colour. */
export type GroupColors = Readonly<Partial<Record<'orange' | 'green' | 'blue', string>>>;

/** The options a viewer starts with. */
export const defaultOptions: Readonly<ViewerOptions> = Object.freeze({
  kernel: 'worker',
  assets: undefined,
  preloadKernel: true,
  modelColours: true,
  controls: true,
  orbitSensitivity: 1,
  orbitPivot: 'auto',
  modelClickPivot: false,
  zoomToCursor: true,
  motionSmoothing: 'light',
  spin: false,
  minHeight: 1e-9,
  maxHeight: 1e12,
  zoomOutLimit: 0.01,
  panLimit: 4,
  navigationAnimation: 200,
  upAxis: 'z',
  viewCube: true,
  motionGizmo: true,
  measure: true,
  sectionPlane: true,
  assemblyTree: true,
  groupDots: true,
  cursor: true,
  selectOnClick: true,
  xraySelect: false,
  inclusiveSelect: false,
  grid: false,
  ruler: false,
  rulerUnit: 'mm',
  theme: 'auto',
  background: '',
  surfaceGrid: null,
  selectedColors: Object.freeze({}),
  highlightColors: Object.freeze({}),
});

type Kind = 'boolean' | 'number' | 'string' | 'object' | readonly string[];

const KINDS: Record<keyof ViewerOptions, Kind> = {
  kernel: ['worker', 'page'],
  assets: 'object',
  preloadKernel: 'boolean',
  modelColours: 'boolean',
  controls: 'boolean',
  orbitSensitivity: 'number',
  orbitPivot: ['auto', 'viewCenter', 'modelCenter'],
  modelClickPivot: 'boolean',
  zoomToCursor: 'boolean',
  motionSmoothing: ['none', 'light', 'full'],
  spin: 'boolean',
  minHeight: 'number',
  maxHeight: 'number',
  zoomOutLimit: 'number',
  panLimit: 'number',
  navigationAnimation: 'number',
  upAxis: ['z', 'y'],
  viewCube: 'boolean',
  motionGizmo: 'boolean',
  measure: 'boolean',
  sectionPlane: 'boolean',
  assemblyTree: 'boolean',
  groupDots: 'boolean',
  cursor: 'boolean',
  selectOnClick: 'boolean',
  xraySelect: 'boolean',
  inclusiveSelect: 'boolean',
  grid: 'boolean',
  ruler: 'boolean',
  rulerUnit: ['mm', 'cm', 'm', 'in'],
  theme: ['auto', 'light', 'dark'],
  background: 'string',
  surfaceGrid: 'object',
  selectedColors: 'object',
  highlightColors: 'object',
};

/** Checks one value against its option's kind; throws `InvalidValue` naming the option. */
export function checkValue(kind: Kind, value: unknown, where: string): void {
  const ok =
    typeof kind === 'string'
      ? typeof value === kind && (kind !== 'number' || Number.isFinite(value))
      : kind.includes(value as string);
  if (!ok) {
    const want = typeof kind === 'string' ? `a ${kind}` : `one of ${kind.join(', ')}`;
    throw invalid(where, `needs ${want}, not ${JSON.stringify(value)}`);
  }
}

/**
 * The options with `input` applied, after every value in `input` is checked, so a bad option
 * changes nothing. `kernel` can only be given when the viewer is made.
 */
export function checkOptions(
  input: unknown,
  current: Readonly<ViewerOptions>,
  creating: boolean,
): ViewerOptions {
  if (typeof input !== 'object' || input === null) {
    throw invalid('options', 'needs an object');
  }
  const next: ViewerOptions = { ...current };
  for (const [key, value] of Object.entries(input)) {
    if (key === 'bindings') continue; // The viewer checks bindings before applying scalar options.
    if (key === 'scheme')
      throw invalid('scheme', 'camera schemes are no longer supported; configure bindings instead');
    if (!(key in KINDS)) {
      throw invalid(key, 'is not an option');
    }
    if ((key === 'kernel' || key === 'assets') && !creating) {
      throw invalid(key, 'can only be set when the viewer is made');
    }
    const name = key as keyof ViewerOptions;
    if (key === 'assets') {
      if (value === undefined) {
        next.assets = undefined;
        continue;
      }
      if (
        typeof value !== 'object' ||
        value === null ||
        Array.isArray(value) ||
        Object.keys(value).length !== 1 ||
        typeof (value as { kernelBaseUrl?: unknown }).kernelBaseUrl !== 'string' ||
        !(value as { kernelBaseUrl: string }).kernelBaseUrl
      )
        throw invalid('assets', 'needs { kernelBaseUrl: non-empty string }');
      next.assets = Object.freeze({
        kernelBaseUrl: (value as { kernelBaseUrl: string }).kernelBaseUrl,
      });
      continue;
    }
    if (key === 'surfaceGrid') {
      next.surfaceGrid = checkSurfaceGrid(value);
      continue;
    }
    if (key === 'selectedColors' || key === 'highlightColors') {
      if (typeof value !== 'object' || value === null || Array.isArray(value))
        throw invalid(key, 'needs an object of group colours');
      for (const [group, color] of Object.entries(value)) {
        if (!['orange', 'green', 'blue'].includes(group))
          throw invalid(`${key}.${group}`, 'is not a selection group');
        if (typeof color !== 'string')
          throw invalid(`${key}.${group}`, `needs a colour, not ${JSON.stringify(color)}`);
      }
      next[key] = Object.freeze({ ...value });
      continue;
    }
    checkValue(KINDS[name], value, key);
    (next as Record<string, unknown>)[name] = value;
  }
  return next;
}
