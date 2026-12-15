// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A section plane, as `viewer.addSection` makes it: a plane, the models it cuts, the colour of its
// cap on closed bodies, whether it cuts edges, and whether its plane is drawn.

import { type ColorInput, parseColor } from '../core/color.ts';
import { CSS_COLORS } from '../core/css-colors.ts';
import { invalid } from '../core/errors.ts';
import { look } from '../core/look.ts';
import type { Instance } from './model.ts';
import type { SectionDraw } from './port.ts';

let nextSectionId = 1;

/** The cap colour of a section that names none: the default part colour, darker. */
export const SECTION_CAP_COLOR = '#7d8f9c';

/** The outline of a section that names none: the look's edge colour, a little wider than edges. */
export const SECTION_OUTLINE = { color: look.edge, width: 1.5 } as const;

/** A section outline: a colour, or a colour and a width in CSS pixels. */
export type SectionOutline = ColorInput | { color?: ColorInput; width?: number };

export type SectionOptions = {
  /** Optional unique name within the viewer. A name cannot change after creation. */
  name?: string;
  /** `[nx, ny, nz, d]`: it keeps the points where `n·p >= d`, the side the normal points to. */
  plane: readonly number[];
  /** The models it cuts, by name; every model when left out or `null`. */
  models?: readonly string[] | null;
  /** The colour of the cap where it cuts a closed body; `null` for no cap. */
  color?: ColorInput | null;
  /** `cut` (the default) cuts the edges too; `keep` leaves them whole. */
  edges?: 'cut' | 'keep';
  /** Whether the plane is drawn, faintly. */
  show?: boolean;
  /**
   * The line round each cut: a colour, or `{ color, width }` with the width in CSS pixels;
   * `null` for none. `SECTION_OUTLINE` by default.
   */
  outline?: SectionOutline | null;
  /** Translation along the normal, rotation about local X/Y, or both. `true` means translate. */
  handle?: boolean | 'translate' | 'rotate' | 'both';
  /**
   * Hides the surfaces and edges of the models it cuts, so that only its caps and outline show:
   * the slice through the model, alone.
   */
  sliceOnly?: boolean;
  /** Draw diagonal hatch marks on filled section faces. */
  hatch?: boolean;
  /** The cap's metalness and roughness, 0 to 1 (Cinema's `section-fill-metalness`, `-roughness`). */
  capMetalness?: number;
  capRoughness?: number;
  /**
   * Whether it joins the other `union` sections that cut a model: together they remove only what is
   * below all of them, as golf-live's `render` does, not what is below any. A
   * model that both kinds cut must also satisfy every ordinary section.
   */
  union?: boolean;
  /**
   * Whether what the sections cut away from the models it cuts is drawn faint, with no cap: the
   * look's `faintOpacity`, and edges at its `faintEdges`.
   */
  ghost?: boolean;
};

/** Changes to a section's options cannot rename it. */
export type SectionPatch = Partial<Omit<SectionOptions, 'name'>>;

/** What a section needs of its viewer. */
export type SectionHost = {
  /** Sends every section to the drawing layer again. */
  sectionsChanged(section: Section, final: boolean, pivot?: readonly number[]): void;
  /** Takes the section out of the viewer. */
  dropSection(section: Section): void;
};

/** One section of a viewer. Change it with `set` or `plane`; `remove` takes it away. */
export class Section {
  /** The section's number: the same for its life, and no other section's on the page. */
  readonly id = nextSectionId++;
  private readonly host: SectionHost;
  private readonly sectionName: string | undefined;

  get name(): string | undefined {
    return this.sectionName;
  }
  private value: SectionDraw;
  private removed = false;

  constructor(host: SectionHost, options: SectionOptions) {
    this.host = host;
    if (options.name !== undefined && (typeof options.name !== 'string' || !options.name.trim())) {
      throw invalid('section.name', 'needs a nonempty name');
    }
    this.sectionName = options.name;
    this.value = read(options, {
      plane: [0, 0, 1, 0],
      models: null,
      cap: SECTION_CAP_COLOR,
      keepEdges: false,
      show: false,
      outline: { ...SECTION_OUTLINE },
      handle: false,
      sliceOnly: false,
      hatch: false,
      capMetalness: 0.16,
      capRoughness: 0.7,
      union: false,
      ghost: false,
    });
  }

  /** The plane, `[nx, ny, nz, d]`, with the normal of unit length. */
  get plane(): number[] {
    return [...this.value.plane];
  }

  set plane(plane: readonly number[]) {
    this.set({ plane });
  }

  /** The section's options as they are now. */
  get options(): Required<Omit<SectionOptions, 'outline' | 'name'>> & {
    outline: { color: string; width: number } | null;
  } {
    return {
      plane: [...this.value.plane],
      models: this.value.models ? [...this.value.models] : null,
      color: this.value.cap,
      edges: this.value.keepEdges ? 'keep' : 'cut',
      show: this.value.show,
      outline: this.value.outline && { ...this.value.outline },
      handle: this.value.handle ?? false,
      sliceOnly: this.value.sliceOnly ?? false,
      hatch: this.value.hatch ?? false,
      capMetalness: this.value.capMetalness ?? 0.16,
      capRoughness: this.value.capRoughness ?? 0.7,
      union: this.value.union ?? false,
      ghost: this.value.ghost ?? false,
    };
  }

  /** Changes the options named; the others stay as they are. */
  set(options: SectionPatch): this {
    return this.update(options, true);
  }

  /** Internal updates from sliders and handles carry their completion state and pivot. */
  update(options: SectionPatch, final: boolean, pivot?: readonly number[]): this {
    if (this.removed) {
      throw invalid('section', 'is removed');
    }
    if (options !== null && typeof options === 'object' && 'name' in options) {
      throw invalid('section.name', 'cannot change a section name');
    }
    this.value = read(options, this.value);
    this.host.sectionsChanged(this, final, pivot);
    return this;
  }

  /** Takes the section away. */
  remove(): void {
    if (this.removed) return;
    this.removed = true;
    this.host.dropSection(this);
  }

  /** The section as the drawing layer takes it. */
  draw(): SectionDraw {
    return {
      ...this.value,
      plane: [...this.value.plane],
      models: this.value.models && [...this.value.models],
      outline: this.value.outline && { ...this.value.outline },
    };
  }
}

/** Checks `options` and gives `before` with them applied. */
function read(options: SectionPatch, before: SectionDraw): SectionDraw {
  if (options === null || typeof options !== 'object') {
    throw invalid('section', 'needs an options object');
  }
  const out = { ...before };
  if (options.plane !== undefined) {
    const plane = options.plane;
    const length = Array.isArray(plane) ? Math.hypot(plane[0], plane[1], plane[2]) : 0;
    if (
      !Array.isArray(plane) ||
      plane.length !== 4 ||
      !plane.every(Number.isFinite) ||
      length === 0
    ) {
      throw invalid('section.plane', 'needs [nx, ny, nz, d] with a nonzero normal');
    }
    out.plane = plane.map((v) => v / length);
  }
  if (options.models !== undefined) {
    const models = options.models;
    if (
      models !== null &&
      (!Array.isArray(models) || !models.every((m) => typeof m === 'string'))
    ) {
      throw invalid('section.models', 'needs model names, or null for every model');
    }
    out.models = models === null ? null : [...models];
  }
  if (options.color !== undefined) {
    out.cap =
      options.color === null ? null : parseColor(options.color, 'section.color', CSS_COLORS);
  }
  if (options.edges !== undefined) {
    if (options.edges !== 'cut' && options.edges !== 'keep') {
      throw invalid('section.edges', "needs 'cut' or 'keep'");
    }
    out.keepEdges = options.edges === 'keep';
  }
  if (options.handle !== undefined) {
    if (![false, true, 'translate', 'rotate', 'both'].includes(options.handle)) {
      throw invalid('section.handle', "needs false, true, 'translate', 'rotate' or 'both'");
    }
    out.handle = options.handle;
  }
  for (const key of ['sliceOnly', 'union', 'ghost', 'hatch'] as const) {
    const value = options[key];
    if (value !== undefined) {
      if (typeof value !== 'boolean') {
        throw invalid(`section.${key}`, 'needs true or false');
      }
      out[key] = value;
    }
  }
  for (const key of ['capMetalness', 'capRoughness'] as const) {
    const value = options[key];
    if (value !== undefined) {
      if (!(typeof value === 'number' && value >= 0 && value <= 1)) {
        throw invalid(`section.${key}`, 'needs a number from 0 to 1');
      }
      out[key] = value;
    }
  }
  if (options.outline !== undefined) {
    out.outline = readOutline(options.outline, before.outline);
  }
  if (options.show !== undefined) {
    if (typeof options.show !== 'boolean') {
      throw invalid('section.show', 'needs true or false');
    }
    out.show = options.show;
  }
  return out;
}

function readOutline(
  outline: SectionOutline | null,
  before: SectionDraw['outline'],
): SectionDraw['outline'] {
  if (outline === null) return null;
  const base = before ?? { ...SECTION_OUTLINE };
  // A colour can be an `{ r, g, b }` object too; options have `color` or `width` instead.
  if (typeof outline === 'object' && !('r' in outline)) {
    const { color, width } = outline;
    if (width !== undefined && !(typeof width === 'number' && width > 0 && width <= 20)) {
      throw invalid('section.outline.width', 'needs a width in CSS pixels, above 0 and at most 20');
    }
    return {
      color:
        color === undefined ? base.color : parseColor(color, 'section.outline.color', CSS_COLORS),
      width: width ?? base.width,
    };
  }
  return {
    color: parseColor(outline as ColorInput, 'section.outline', CSS_COLORS),
    width: base.width,
  };
}

/**
 * The cap a section draws where it cuts an instance's closed body. It names the section and the
 * instance, not where the plane is, so a selected cap stays selected as the section moves.
 */
export class SectionCap {
  readonly section: Section;
  readonly instance: Instance;

  constructor(section: Section, instance: Instance) {
    this.section = section;
    this.instance = instance;
  }
}
