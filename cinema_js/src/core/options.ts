// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from './errors.ts';

/** Cinema's control schemes (DESIGN.md §8.1.2). */
export type SchemeName =
  | 'select'
  | 'default'
  | 'catia'
  | 'creo'
  | 'fusion360'
  | 'onshape'
  | 'siemens-nx'
  | 'solidworks';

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
  scheme: SchemeName;
  orbitSensitivity: number;
  /**
   * What an orbit turns about: `auto` uses the box centre when its bounding sphere fits on screen,
   * otherwise the point at the middle of the view. Its choice stays until a pan, zoom, camera set
   * or bounds change. `modelCenter` uses the box centre unless a model press selects a point
   * through `modelClickPivot` or the Onshape scheme. A missed centre ray uses the box centre.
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
  partsList: boolean;
  /**
   * A click selects the face under the cursor, and a click off the model clears the selection.
   * Shift and click adds the face or removes it. In a scheme whose left button does not move the
   * camera (`select`, the default), a left drag draws a box and selects every face that is fully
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
  background: string;
};

/** The options a viewer starts with. */
export const defaultOptions: Readonly<ViewerOptions> = Object.freeze({
  kernel: 'worker',
  assets: undefined,
  preloadKernel: true,
  modelColours: true,
  controls: true,
  scheme: 'select',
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
  partsList: false,
  selectOnClick: true,
  xraySelect: false,
  inclusiveSelect: false,
  grid: false,
  ruler: false,
  rulerUnit: 'mm',
  theme: 'auto',
  background: '',
});

type Kind = 'boolean' | 'number' | 'string' | 'object' | readonly string[];

const SCHEMES = [
  'select',
  'default',
  'catia',
  'creo',
  'fusion360',
  'onshape',
  'siemens-nx',
  'solidworks',
] as const;

const KINDS: Record<keyof ViewerOptions, Kind> = {
  kernel: ['worker', 'page'],
  assets: 'object',
  preloadKernel: 'boolean',
  modelColours: 'boolean',
  controls: 'boolean',
  scheme: SCHEMES,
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
  partsList: 'boolean',
  selectOnClick: 'boolean',
  xraySelect: 'boolean',
  inclusiveSelect: 'boolean',
  grid: 'boolean',
  ruler: 'boolean',
  rulerUnit: ['mm', 'cm', 'm', 'in'],
  theme: ['auto', 'light', 'dark'],
  background: 'string',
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
    checkValue(KINDS[name], value, key);
    (next as Record<string, unknown>)[name] = value;
  }
  return next;
}
