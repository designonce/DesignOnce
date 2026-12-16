// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from './errors.ts';
import { checkValue } from './options.ts';

/** The style options (DESIGN.md §5.4). Each is also a property of the styled object. */
export type StyleOptions = {
  color: string;
  opacity: number;
  visible: boolean;
  /** `'hidden'`: takes picks even where it is not drawn (hidden or fully transparent). */
  pickable: boolean | 'hidden';
  surface: 'shaded' | 'edges' | 'wireframe';
  strokeWidth: number;
  /** Include a face's CAD boundaries and view-dependent contour. */
  borderCurves: boolean;
  /** Real CAD curves can be drawn as lines or model-space tubes. */
  curveShape: 'line' | 'tube';
  /** Tube radius in model millimetres; there is no implicit radius. */
  tubeRadius?: number;
  strokeStyle: 'solid' | 'dashed' | 'dotted';
  outline: string;
  /** `front` draws the whole outline over everything; `normal` only where the instance shows. */
  outlineDepth: OutlineDepth;
  showThrough: boolean;
  thickness: { min: number; max: number } | null;
  position: [number, number, number];
  rotation: [number, number, number];
  duration: number;
  /** How the surface mixes with what is behind it (Cinema's `blend-mode`). */
  blendMode: BlendMode;
  /**
   * `overlay` draws over the rest with its own depth; `xray` through everything; `underlay` under
   * everything, so every other surface draws over it (`depth-mode`).
   */
  depthMode: DepthMode;
  /** Which sides of the surface are drawn (`side`). */
  side: 'front' | 'back' | 'double';
  /** A computed look in place of the colours (`computed-material`). */
  computedMaterial: ComputedMaterial;
  /** The colours of the `thickness` look, thinnest first: 2 to 4 (`computed-material-colors`). */
  computedMaterialColors: string[];
};

/** The style options as a read of several targets gives them: `undefined` where their values differ. */
export type StyleRead = { [K in keyof StyleOptions]: StyleOptions[K] | undefined };

export const BLEND_MODES = ['normal', 'add', 'multiply', 'premultiplied', 'screen'] as const;
export type BlendMode = (typeof BLEND_MODES)[number];
export const DEPTH_MODES = ['normal', 'overlay', 'xray', 'underlay'] as const;
export const OUTLINE_DEPTHS = ['normal', 'front'] as const;
export type OutlineDepth = (typeof OUTLINE_DEPTHS)[number];
export type DepthMode = (typeof DEPTH_MODES)[number];
export const COMPUTED_MATERIALS = ['none', 'depth-map', 'scene-normal', 'thickness'] as const;
/** The `thickness` look's colours by default: thin red, through yellow, to thick blue. */
export const THICKNESS_COLORS = ['#d62728', '#f2c14e', '#2c7fb8'];
export type ComputedMaterial = (typeof COMPUTED_MATERIALS)[number];

/** The style of anything nothing has styled. An empty `color` means the part's own colour. */
export const defaultStyle: Readonly<StyleOptions> = Object.freeze<StyleOptions>({
  color: '',
  opacity: 1,
  visible: true,
  pickable: true,
  surface: 'shaded',
  strokeWidth: 1,
  borderCurves: false,
  curveShape: 'line',
  strokeStyle: 'solid',
  outline: 'none',
  outlineDepth: 'normal',
  showThrough: false,
  thickness: null,
  position: [0, 0, 0],
  rotation: [0, 0, 0],
  duration: 0,
  blendMode: 'normal',
  depthMode: 'normal',
  side: 'front',
  computedMaterial: 'none',
  computedMaterialColors: THICKNESS_COLORS,
});

/** What a style is set on: a model, a node or instance by path (`''` is the model), an entity. */
export type StyleTarget = { model: string; path: string; entity?: string };

const SIMPLE: Partial<Record<keyof StyleOptions, Parameters<typeof checkValue>[0]>> = {
  opacity: 'number',
  visible: 'boolean',
  surface: ['shaded', 'edges', 'wireframe'],
  strokeWidth: 'number',
  borderCurves: 'boolean',
  curveShape: ['line', 'tube'],
  strokeStyle: ['solid', 'dashed', 'dotted'],
  outline: 'string',
  outlineDepth: OUTLINE_DEPTHS,
  showThrough: 'boolean',
  duration: 'number',
  color: 'string',
  blendMode: BLEND_MODES,
  depthMode: DEPTH_MODES,
  side: ['front', 'back', 'double'],
  computedMaterial: COMPUTED_MATERIALS,
};

/**
 * Checks style options. Colours must already be `#rrggbb` (the API layer parses them first);
 * `position` and `rotation` must be three finite numbers.
 */
export function checkStyle(input: unknown, where: string): Partial<StyleOptions> {
  if (typeof input !== 'object' || input === null) {
    throw invalid(where, 'needs an object of style options');
  }
  for (const [key, value] of Object.entries(input)) {
    const kind = SIMPLE[key as keyof StyleOptions];
    if (kind) {
      checkValue(kind, value, `${where}.${key}`);
    } else if (key === 'pickable') {
      if (value !== true && value !== false && value !== 'hidden') {
        throw invalid(
          `${where}.pickable`,
          `needs true, false or 'hidden', not ${JSON.stringify(value)}`,
        );
      }
    } else if (key === 'position' || key === 'rotation') {
      const ok = Array.isArray(value) && value.length === 3 && value.every(Number.isFinite);
      if (!ok) {
        throw invalid(`${where}.${key}`, 'needs three finite numbers');
      }
    } else if (key === 'tubeRadius') {
      if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) {
        throw invalid(`${where}.tubeRadius`, 'needs a positive finite radius in millimetres');
      }
    } else if (key === 'thickness') {
      const ok =
        value === null ||
        (typeof value === 'object' &&
          Number.isFinite((value as { min: number }).min) &&
          Number.isFinite((value as { max: number }).max) &&
          (value as { min: number }).min < (value as { max: number }).max);
      if (!ok) {
        throw invalid(`${where}.thickness`, 'needs { min, max } with min below max, or null');
      }
    } else if (key === 'computedMaterialColors') {
      const ok =
        Array.isArray(value) &&
        value.length >= 2 &&
        value.length <= 4 &&
        value.every((c) => typeof c === 'string');
      if (!ok) {
        throw invalid(`${where}.computedMaterialColors`, 'needs 2 to 4 colours');
      }
    } else {
      throw invalid(`${where}.${key}`, 'is not a style option');
    }
  }
  return input as Partial<StyleOptions>;
}

const key = (path: string, entity?: string) => (entity ? `${path}#${entity}` : path);

/** The parent paths of a path, nearest first, ending with the model (`''`). */
function ancestors(path: string): string[] {
  const out: string[] = [];
  let p = path;
  while (p !== '') {
    p = p.slice(0, p.lastIndexOf('/'));
    out.push(p);
  }
  return out;
}

/**
 * The styles set on models, nodes, instances and entities. A face, edge or vertex style is used
 * before its instance's, and an instance's before its nodes'. Later values replace earlier ones.
 */
export class StyleTable {
  private readonly models = new Map<string, Map<string, Partial<StyleOptions>>>();
  /** The entities with styles of their own, by model and path. */
  private readonly entities = new Map<string, Map<string, Set<string>>>();
  /** The paths hidden over their styles, by model. */
  private readonly hiddenPaths = new Map<string, Set<string>>();
  /** The paths drawn over their styles, by model. */
  private readonly shownPaths = new Map<string, Set<string>>();

  /** Draws the node or instance at `path` and everything under it, over any style, or stops. */
  setShown(model: string, path: string, shown: boolean): void {
    const paths = this.shownPaths.get(model) ?? new Set<string>();
    if (shown) paths.add(path);
    else paths.delete(path);
    this.shownPaths.set(model, paths);
  }

  /** Whether the node or instance at `path` was shown itself, not through a node above it. */
  isShown(model: string, path: string): boolean {
    return this.shownPaths.get(model)?.has(path) ?? false;
  }

  /** Hides the node or instance at `path` and everything under it, over any style, or shows it. */
  setHidden(model: string, path: string, hidden: boolean): void {
    const paths = this.hiddenPaths.get(model) ?? new Set<string>();
    if (hidden) paths.add(path);
    else paths.delete(path);
    this.hiddenPaths.set(model, paths);
  }

  /** Whether the node or instance at `path` was hidden itself, not through a node above it. */
  isHidden(model: string, path: string): boolean {
    return this.hiddenPaths.get(model)?.has(path) ?? false;
  }

  /** Every style set, to give back to `restore`. */
  snapshot(): unknown {
    return {
      models: new Map(
        [...this.models].map(([m, t]) => [m, new Map([...t].map(([k, v]) => [k, { ...v }]))]),
      ),
      entities: new Map(
        [...this.entities].map(([m, t]) => [m, new Map([...t].map(([k, v]) => [k, new Set(v)]))]),
      ),
    };
  }

  /** Puts back the styles of a `snapshot`, as they were. */
  restore(snapshot: unknown): void {
    const { models, entities } = snapshot as {
      models: Map<string, Map<string, Partial<StyleOptions>>>;
      entities: Map<string, Map<string, Set<string>>>;
    };
    this.models.clear();
    this.entities.clear();
    for (const [m, t] of models) this.models.set(m, new Map(t));
    for (const [m, t] of entities) this.entities.set(m, new Map(t));
  }

  /**
   * Puts back each target's styles that changed from snapshot `before` to snapshot `after`, as
   * `before` had them, while they are still as `after` has them: a change made since stays.
   */
  revert(before: unknown, after: unknown): void {
    type Models = Map<string, Map<string, Partial<StyleOptions>>>;
    const was = (before as { models: Models }).models;
    const then = (after as { models: Models }).models;
    const same = (a: unknown, b: unknown) =>
      JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
    for (const model of new Set([...was.keys(), ...then.keys()])) {
      const old = was.get(model);
      const set = then.get(model);
      for (const k of new Set([...(old?.keys() ?? []), ...(set?.keys() ?? [])])) {
        const from = old?.get(k);
        const to = set?.get(k);
        if (same(from, to) || !same(this.models.get(model)?.get(k), to)) continue;
        const [path, entity] = k.split('#');
        this.set({ model, path, entity }, null);
        if (from) this.set({ model, path, entity }, from);
      }
    }
  }

  /** Merges `style` into the target's own styles, or removes them all for `null`. */
  set(target: StyleTarget, style: Partial<StyleOptions> | null): void {
    let table = this.models.get(target.model);
    if (!table) {
      table = new Map();
      this.models.set(target.model, table);
    }
    const k = key(target.path, target.entity);
    if (style === null) {
      table.delete(k);
    } else {
      table.set(k, { ...table.get(k), ...style });
    }
    if (target.entity) {
      let paths = this.entities.get(target.model);
      if (!paths) {
        paths = new Map();
        this.entities.set(target.model, paths);
      }
      const entities = paths.get(target.path) ?? new Set();
      if (style === null) {
        entities.delete(target.entity);
      } else {
        entities.add(target.entity);
      }
      paths.set(target.path, entities);
    }
  }

  /** Checks a patch against the target's final inherited style before any mutation. */
  checkCurve(target: StyleTarget, patch: Partial<StyleOptions>, where: string): void {
    const next = { ...this.resolve(target), ...patch };
    if (next.curveShape === 'tube' && next.tubeRadius === undefined) {
      throw invalid(`${where}.tubeRadius`, 'needs a positive radius for tube curves');
    }
  }

  /** Checks that a parent style edit has not left a child tube without a radius. */
  checkAllCurves(model: string, where: string): void {
    for (const target of this.models.get(model)?.keys() ?? []) {
      const [path, entity] = target.split('#');
      this.checkCurve({ model, path, entity }, {}, where);
    }
  }

  /** The styles set on the target itself, without what it inherits. */
  own(target: StyleTarget): Partial<StyleOptions> {
    return this.models.get(target.model)?.get(key(target.path, target.entity)) ?? {};
  }

  /** Every option, with the value in effect on the target. */
  resolve(target: StyleTarget): StyleOptions {
    const table = this.models.get(target.model);
    const layers: Partial<StyleOptions>[] = [];
    if (table) {
      for (const p of [...ancestors(target.path)].reverse()) {
        layers.push(table.get(p) ?? {});
      }
      layers.push(table.get(target.path) ?? {});
      if (target.entity) {
        layers.push(table.get(key(target.path, target.entity)) ?? {});
      }
    }
    const resolved: StyleOptions = Object.assign({}, defaultStyle, ...layers);
    const at = [target.path, ...ancestors(target.path)];
    const hidden = this.hiddenPaths.get(target.model);
    const shown = this.shownPaths.get(target.model);
    if (hidden?.size && at.some((p) => hidden.has(p))) {
      // Hidden in the tree, it takes no picks either, even with `pickable: 'hidden'`.
      resolved.visible = false;
      if (resolved.pickable === 'hidden') resolved.pickable = false;
    } else if (shown?.size && at.some((p) => shown.has(p))) resolved.visible = true;
    return resolved;
  }

  /** Keeps occurrence styles and visibility attached to their surviving leaves. */
  remapPaths(model: string, paths: (path: string) => string[]): void {
    const previous = this.models.get(model);
    const hidden = this.hiddenPaths.get(model);
    const shown = this.shownPaths.get(model);
    this.drop(model);
    for (const [target, style] of previous ?? []) {
      const [old, entity] = target.split('#');
      for (const path of paths(old)) this.set({ model, path, entity }, style);
    }
    for (const old of hidden ?? []) {
      for (const path of paths(old)) this.setHidden(model, path, true);
    }
    for (const old of shown ?? []) {
      for (const path of paths(old)) this.setShown(model, path, true);
    }
  }

  /** Forgets every style of a model. */
  drop(model: string): void {
    this.models.delete(model);
    this.entities.delete(model);
    this.hiddenPaths.delete(model);
    this.shownPaths.delete(model);
  }

  /** The entity targets at one path with styles of their own. */
  entityTargetsAt(model: string, path: string): StyleTarget[] {
    const entities = this.entities.get(model)?.get(path);
    return entities ? [...entities].map((entity) => ({ model, path, entity })) : [];
  }

  /** The entity targets of a model, for checking them after a live edit. */
  entityTargets(model: string): StyleTarget[] {
    const table = this.models.get(model);
    if (!table) {
      return [];
    }
    return [...table.keys()]
      .filter((k) => k.includes('#'))
      .map((k) => {
        const [path, entity] = k.split('#');
        return { model, path, entity };
      });
  }
}
