// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The objects of a model (DESIGN.md §4.3, §5.3): `Model`, `Node`, `Instance`, the lists and
// selections that `find`, `findAll` and `faces` give, and `Script`.

import { type ColorInput, parseColor } from '../core/color.ts';
import { invalid, ViewerError } from '../core/errors.ts';
import { type OccurrenceRef, sameOccurrence } from '../core/occurrence.ts';
import { checkStyle, type StyleOptions, type StyleRead, type StyleTable } from '../core/style.ts';
import { Vec3 } from '../core/vec3.ts';
import type { Box } from '../core/views.ts';
import type { GolfLocation, GolfPart } from '../kernel/golf-types.ts';
import type { TreeNodeData } from '../kernel/tree.ts';
import type { TransferPartUse } from '../transfer/read.ts';
import type { ModelOwnerToken } from './model-owner.ts';
import type { DisplayRecord } from './render-request.ts';
import type { Feature } from './sources.ts';

/** What the model objects need from their viewer. */
export interface ModelHost {
  displayOnly?(model: string): boolean;
  transferSelections?(
    model: string,
  ): import('../transfer/selection.ts').TransferSelections | undefined;
  readonly styles: StyleTable;
  ownerToken(model: string): ModelOwnerToken;
  assertCurrentOwner(model: string, token: ModelOwnerToken): void;
  geometryRevision(model: string): number | undefined;
  /** The tree of a model as the kernel last sent it. */
  nodes(model: string): TreeNodeData[];
  /**
   * The load of the model shown under a name: a new value each time a model of that name is
   * loaded, and `undefined` while none is.
   */
  loadOf(model: string): unknown;
  /**
   * Sends the styles of a model to the drawing layer again: of the bodies of the instances at or
   * under `paths`, or of every body when `paths` is left out.
   */
  restyle(model: string, duration?: number, paths?: string[]): void;
  visibilityChanged(model: string, paths: string[]): void;
  /** The golf part of a definition, in page mode. */
  part(model: string, name: string): GolfPart | undefined;
  definitionName(model: string, part: GolfPart): string;
  location(model: string, path: string): GolfLocation | undefined;
  toPage(model: string, name: string): Promise<GolfPart>;
  features(model: string): Feature[];
  info(model: string, path: string, ids: string[]): Promise<Record<string, number | string>>;
  replaceModel(model: string, owner: ModelOwnerToken, name: string, edited: unknown): Promise<void>;
  removeModel(model: string, owner: ModelOwnerToken): Promise<void>;
  applyChange(
    model: string,
    source: string | URL | ArrayBuffer | Uint8Array | Blob,
    owner: ModelOwnerToken,
  ): Promise<void>;
  /** The drawn faces of a definition, by id: each face's points, in the part's frame. */
  drawnFaces(model: string, part: string): ReadonlyMap<string, Float32Array>;
  /** The ids of a part's drawn edges. */
  drawnEdgeIds(model: string, part: string): string[];
  /** The placements of split-index row `row`, or `undefined` when not loaded from an index. */
  partUses(model: string, row: number): readonly TransferPartUse[] | undefined;
  /** The box of what a model or node draws, placed and moved by styles; `null` if it draws nothing. */
  boundsOf(target: Model | Node | Selection): Box | null;
  colorNames: Readonly<Record<string, number>>;
}

/** Checks style input and turns colours into `#rrggbb`. */
export function readStyle(
  input: unknown,
  where: string,
  names: Readonly<Record<string, number>>,
): Partial<StyleOptions> {
  if (typeof input !== 'object' || input === null) {
    throw invalid(where, 'needs an object of style options');
  }
  const out: Record<string, unknown> = { ...input };
  for (const key of ['color', 'outline'] as const) {
    if (key in out && !(key === 'outline' && out[key] === 'none')) {
      out[key] = parseColor(out[key] as ColorInput, `${where}.${key}`, names);
    }
  }
  if (Array.isArray(out.computedMaterialColors)) {
    out.computedMaterialColors = out.computedMaterialColors.map((c: ColorInput, i: number) =>
      parseColor(c, `${where}.computedMaterialColors[${i}]`, names),
    );
  }
  for (const key of ['position', 'rotation'] as const) {
    if (key in out && out[key] !== null && typeof out[key] === 'object') {
      const v = out[key] as { x?: number; y?: number; z?: number } & ArrayLike<number>;
      out[key] = 'x' in v ? [v.x, v.y, v.z] : [v[0], v[1], v[2]];
    }
  }
  return checkStyle(out, where);
}

/** The style options that are also properties (all but `duration`). */
const PROPERTIES = [
  'color',
  'opacity',
  'visible',
  'pickable',
  'surface',
  'strokeWidth',
  'borderCurves',
  'curveShape',
  'tubeRadius',
  'strokeStyle',
  'outline',
  'outlineDepth',
  'showThrough',
  'thickness',
  'position',
  'rotation',
  'blendMode',
  'depthMode',
  'side',
  'computedMaterial',
  'computedMaterialColors',
] as const;

/** A style option as a property takes it: a real value, never `undefined`. */
type StyleWrite = Required<StyleOptions>;

/**
 * The style options as properties, which `styleProperties` defines at run time. A read gives
 * `undefined` where the targets disagree, such as faces of a selection with different colours; a
 * write takes a real value. Colours can be set in any form `ColorInput` allows. `position` and
 * `rotation` are left out on purpose: they read as a live `Vec3`, not as their `StyleOptions`
 * value.
 */
export interface Styled {
  get color(): StyleRead['color'];
  set color(value: ColorInput);
  get opacity(): StyleRead['opacity'];
  set opacity(value: StyleWrite['opacity']);
  get visible(): StyleRead['visible'];
  set visible(value: StyleWrite['visible']);
  get pickable(): StyleRead['pickable'];
  set pickable(value: StyleWrite['pickable']);
  get surface(): StyleRead['surface'];
  set surface(value: StyleWrite['surface']);
  get strokeWidth(): StyleRead['strokeWidth'];
  set strokeWidth(value: StyleWrite['strokeWidth']);
  get borderCurves(): StyleRead['borderCurves'];
  set borderCurves(value: StyleWrite['borderCurves']);
  get curveShape(): StyleRead['curveShape'];
  set curveShape(value: StyleWrite['curveShape']);
  get tubeRadius(): StyleRead['tubeRadius'];
  set tubeRadius(value: StyleWrite['tubeRadius']);
  get strokeStyle(): StyleRead['strokeStyle'];
  set strokeStyle(value: StyleWrite['strokeStyle']);
  /** Reads as `#rrggbb` or `none`; set a colour or `none`. */
  get outline(): StyleRead['outline'];
  set outline(value: ColorInput);
  get outlineDepth(): StyleRead['outlineDepth'];
  set outlineDepth(value: StyleWrite['outlineDepth']);
  get showThrough(): StyleRead['showThrough'];
  set showThrough(value: StyleWrite['showThrough']);
  get thickness(): StyleRead['thickness'];
  set thickness(value: StyleWrite['thickness']);
  get blendMode(): StyleRead['blendMode'];
  set blendMode(value: StyleWrite['blendMode']);
  get depthMode(): StyleRead['depthMode'];
  set depthMode(value: StyleWrite['depthMode']);
  get side(): StyleRead['side'];
  set side(value: StyleWrite['side']);
  get computedMaterial(): StyleRead['computedMaterial'];
  set computedMaterial(value: StyleWrite['computedMaterial']);
  get computedMaterialColors(): StyleRead['computedMaterialColors'];
  set computedMaterialColors(value: readonly ColorInput[]);
}

/** Something with styles: its targets in the style table. */
// biome-ignore lint/suspicious/noUnsafeDeclarationMerging: `styleProperties` defines the interface's properties at run time on `Selection`, `Node` and `Model`; `Instance` inherits them from `Node`.
export abstract class Styled {
  protected abstract readonly owner: ModelHost;
  protected abstract readonly modelName: string;
  protected abstract readonly token: ModelOwnerToken;
  assertCurrent(): void {
    this.owner.assertCurrentOwner(this.modelName, this.token);
  }
  protected abstract targets(): Array<{ path: string; entity?: string }>;

  /** Sets styles (merged with what is set), or removes them for `null`; with no argument, reads. */
  style(): StyleRead | undefined;
  style(options: Record<string, unknown> | null): this;
  style(options?: Record<string, unknown> | null): StyleRead | undefined | this;
  style(options?: Record<string, unknown> | null): StyleRead | undefined | this {
    this.assertCurrent();
    if (options === undefined) {
      const values = this.targets().map((t) =>
        this.owner.styles.resolve({ model: this.modelName, ...t }),
      );
      if (values.length === 0) {
        return undefined;
      }
      const first = values[0];
      const out: Record<string, unknown> = {};
      for (const key of Object.keys(first) as Array<keyof StyleOptions>) {
        const a = JSON.stringify(first[key]);
        out[key] = values.every((v) => JSON.stringify(v[key]) === a) ? first[key] : undefined;
      }
      return out as StyleRead;
    }
    let duration = 0;
    let checked: Partial<StyleOptions> | null = null;
    if (options !== null) {
      checked = readStyle(options, 'style', this.owner.colorNames);
      duration = checked.duration ?? 0;
      const { duration: _, ...rest } = checked;
      checked = rest;
    }
    const targets = this.targets();
    if (checked) {
      for (const t of targets) {
        this.owner.styles.checkCurve({ model: this.modelName, ...t }, checked, 'style');
      }
    }
    const curveWrite = checked === null || 'curveShape' in checked || 'tubeRadius' in checked;
    const saved = curveWrite ? this.owner.styles.snapshot() : undefined;
    try {
      for (const t of targets) {
        this.owner.styles.set({ model: this.modelName, ...t }, checked);
      }
      if (curveWrite) this.owner.styles.checkAllCurves(this.modelName, 'style');
    } catch (error) {
      if (saved) this.owner.styles.restore(saved);
      throw error;
    }
    this.owner.restyle(
      this.modelName,
      duration,
      targets.map((t) => t.path),
    );
    return this;
  }
}

/** Some styles set on a model, node, instance or selection itself, as `restoreOwnStyles` takes. */
export type OwnStyles = {
  target: Styled;
  /** The options saved: each is put back, or removed if it was not set. */
  keys: string[];
  values: Array<{ path: string; entity?: string; style: Partial<StyleOptions> }>;
  /** The load of the target's model when the styles were read (`ModelHost.loadOf`). */
  load: unknown;
};

type StyledInside = Styled & { owner: ModelHost; modelName: string; targets: Styled['targets'] };

/** The options `keys` as set on `target` itself, without what it inherits, to put back later. */
export function ownStyles(target: Styled, keys: string[]): OwnStyles {
  const t = target as unknown as StyledInside;
  t.assertCurrent();
  return {
    target,
    keys,
    values: t.targets().map((at) => {
      const own = t.owner.styles.own({ model: t.modelName, ...at }) as Record<string, unknown>;
      return {
        ...at,
        style: Object.fromEntries(keys.filter((k) => k in own).map((k) => [k, own[k]])),
      };
    }),
    load: t.owner.loadOf(t.modelName),
  };
}

/**
 * Puts back, at once, the options `ownStyles` read: each as it was then, or removed if it was not
 * set. The target's other options stay as they are now. With `set`, the options the caller set
 * after reading them, an option is put back only where it still has the value in `set`: a change
 * made since by other code stays. Throws `NotFound` once the target's model was removed, as any
 * stale reference does, and does nothing once the model was loaded again since.
 */
export function restoreOwnStyles(saved: OwnStyles, set?: Record<string, unknown>): void {
  const t = saved.target as unknown as StyledInside;
  t.assertCurrent();
  if (saved.load === undefined || t.owner.loadOf(t.modelName) !== saved.load) return;
  const ours = set && (readStyle(set, 'set', t.owner.colorNames) as Record<string, unknown>);
  const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  for (const { style, ...at } of saved.values) {
    const where = { model: t.modelName, ...at };
    const now = t.owner.styles.own(where) as Record<string, unknown>;
    const next: Record<string, unknown> = { ...now };
    for (const k of saved.keys) {
      if (ours && k in ours && !same(now[k], ours[k])) continue;
      if (k in style) next[k] = (style as Record<string, unknown>)[k];
      else delete next[k];
    }
    t.owner.styles.set(where, null);
    if (Object.keys(next).length > 0) t.owner.styles.set(where, next as Partial<StyleOptions>);
  }
  t.owner.restyle(
    t.modelName,
    0,
    saved.values.map((v) => v.path),
  );
}

/** Adds each style option as a property; `position` and `rotation` give a live `Vec3`. */
function styleProperties(target: { prototype: Styled }): void {
  for (const name of PROPERTIES) {
    Object.defineProperty(target.prototype, name, {
      get(this: Styled) {
        const value = this.style()?.[name];
        if ((name === 'position' || name === 'rotation') && Array.isArray(value)) {
          const [x, y, z] = value as number[];
          const v = new Vec3(x, y, z);
          v.onChange = () => this.style({ [name]: v.toArray() });
          return v;
        }
        return value;
      },
      set(this: Styled, value: unknown) {
        this.style({ [name]: value });
      },
      configurable: true,
    });
  }
}

/** Faces, edges, marks or vertices of one instance. */
export class Selection extends Styled {
  readonly instance: Instance;
  readonly occurrenceRef: OccurrenceRef | undefined;
  private readonly revision: number | undefined;
  private readonly entityIds: string[];
  get ids(): string[] {
    this.assertCurrent();
    if (this.owner.displayOnly?.(this.modelName)) return [];
    const ids = this.owner.transferSelections?.(this.modelName);
    return this.entityIds.map((record) => ids?.stable(this.instance.path, record) ?? record);
  }

  /** @internal */
  get drawRecords(): string[] {
    this.assertCurrent();
    return [...this.entityIds];
  }
  protected readonly owner: ModelHost;
  protected readonly modelName: string;
  protected readonly token: ModelOwnerToken;

  constructor(instance: Instance, ids: string[], revision?: number) {
    super();
    this.instance = instance;
    this.entityIds = [...ids];
    this.owner = instance.model.owner;
    this.modelName = instance.model.name;
    this.token = instance.model.tokenValue;
    this.occurrenceRef = instance.occurrenceRef;
    this.revision = revision;
  }

  override assertCurrent(): void {
    super.assertCurrent();
    if (
      this.revision !== undefined &&
      this.owner.geometryRevision(this.modelName) !== this.revision
    )
      throw new ViewerError('NotFound', 'selection belongs to an earlier geometry revision');
    if (this.occurrenceRef) {
      const current = this.instance.occurrenceRef;
      if (!current || !sameOccurrence(current, this.occurrenceRef))
        throw new ViewerError('NotFound', 'selection occurrence has changed');
    }
  }

  protected targets() {
    this.assertCurrent();
    const records = this.drawRecords.flatMap((id) =>
      id.startsWith('Body(') ? this.instance.faceRecords() : [id],
    );
    return records.map((entity) => ({ path: this.instance.path, entity }));
  }

  /**
   * The box of the instance these entities belong to, placed and moved by its styles; `null` if it
   * draws nothing. A fit target for the camera.
   */
  bounds(): Box | null {
    this.assertCurrent();
    return this.owner.boundsOf(this);
  }

  /** golf's values for these entities. */
  async info(): Promise<Record<string, number | string>> {
    this.assertCurrent();
    return this.owner.info(this.modelName, this.instance.path, this.drawRecords);
  }
}
styleProperties(Selection);

/** A group in a model's tree. */
export class Node extends Styled {
  readonly model: Model;
  readonly path: string;
  protected readonly owner: ModelHost;
  protected readonly modelName: string;
  protected readonly token: ModelOwnerToken;

  constructor(model: Model, path: string) {
    super();
    this.model = model;
    this.path = path;
    this.owner = model.owner;
    this.modelName = model.name;
    this.token = model.tokenValue;
  }

  protected data(): TreeNodeData {
    this.assertCurrent();
    const node = this.owner.nodes(this.modelName).find((n) => n.path === this.path);
    if (!node) {
      throw new ViewerError('NotFound', `model ${this.modelName} has no node ${this.path}`);
    }
    return node;
  }

  protected targets() {
    this.assertCurrent();
    return [{ path: this.path }];
  }

  get name(): string {
    return this.data().name;
  }

  get parent(): Node | null {
    const parent = this.data().parent;
    return parent === '' ? null : this.model.node(parent);
  }

  /**
   * Hidden with everything under it, over any style: a page's way to let the user hide a part
   * whatever its views style. Not drawn, and not measured by the ruler, while true.
   */
  get hidden(): boolean {
    this.assertCurrent();
    return this.owner.styles.isHidden(this.modelName, this.path);
  }

  set hidden(on: boolean) {
    this.assertCurrent();
    if (this.hidden === on) return;
    this.owner.styles.setHidden(this.modelName, this.path, on);
    this.owner.visibilityChanged(this.modelName, [this.path]);
    this.owner.restyle(this.modelName, 0, [this.path]);
  }

  /**
   * Drawn with everything under it, over any style, unless also `hidden`: a page's way to let the
   * user show a part its views hide.
   */
  get shown(): boolean {
    this.assertCurrent();
    return this.owner.styles.isShown(this.modelName, this.path);
  }

  set shown(on: boolean) {
    this.assertCurrent();
    if (this.shown === on) return;
    this.owner.styles.setShown(this.modelName, this.path, on);
    this.owner.visibilityChanged(this.modelName, [this.path]);
    this.owner.restyle(this.modelName, 0, [this.path]);
  }

  get children(): Array<Node | Instance> {
    this.assertCurrent();
    return this.owner
      .nodes(this.modelName)
      .filter((n) => n.parent === this.path)
      .map((n) => this.model.node(n.path));
  }

  /**
   * The box of the instances at and under this node, placed and moved by their styles; `null` if
   * they draw nothing. A fit target for the camera.
   */
  bounds(): Box | null {
    this.assertCurrent();
    return this.owner.boundsOf(this);
  }

  /** Visits this node and everything below it. */
  traverse(fn: (node: Node | Instance) => void): void {
    this.assertCurrent();
    fn(this);
    for (const child of this.children) {
      child.traverse(fn);
    }
  }
}
styleProperties(Node);

/** One placed part. */
export class Instance extends Node {
  /** The golf part: the definition (in worker mode, a handle with `toPage()`). */
  get part(): GolfPart | { name: string; toPage(): Promise<GolfPart> } {
    this.assertCurrent();
    const name = this.data().part ?? this.name;
    return (
      this.owner.part(this.modelName, name) ?? {
        name,
        toPage: () => {
          this.assertCurrent();
          return this.owner.toPage(this.modelName, name);
        },
      }
    );
  }

  /** The instance's golf location, in page mode. */
  get location(): GolfLocation | undefined {
    this.assertCurrent();
    return this.owner.location(this.modelName, this.path);
  }

  /** The part moved to where this instance is, in page mode. */
  get placed(): GolfPart | undefined {
    const part = this.part as GolfPart;
    const location = this.location;
    if (typeof part.move_by !== 'function' || !location) return undefined;
    part.move_by(location);
    return part;
  }

  /** @internal Presentation and rendering records are scoped to the source file. */
  faceRecords() {
    return [...this.drawn().keys()];
  }

  /** @internal */
  presentationId(record: string) {
    return this.owner.transferSelections?.(this.modelName)?.stable(this.path, record) ?? record;
  }

  private requireIdentity() {
    if (this.owner.displayOnly?.(this.modelName))
      throw new ViewerError(
        'CapabilityMissing',
        'This model has no entity IDs. Select the original hit.',
      );
  }

  private entities(ids: string | string[], kinds: string[]): Selection {
    this.assertCurrent();
    const lookup = this.owner.transferSelections?.(this.modelName);
    this.requireIdentity();
    const records = [ids].flat().map((id) => {
      const record = lookup?.record(this.path, id);
      if (record && !kinds.some((kind) => record.startsWith(`${kind}(`)))
        throw new ViewerError('NotFound', 'wrong entity kind');
      return record ?? id;
    });
    return new Selection(
      this,
      records,
      lookup?.tracked ? this.owner.geometryRevision(this.modelName) : undefined,
    );
  }

  faces(idOrIds: string | string[]): Selection {
    return this.entities(idOrIds, ['Face']);
  }

  edges(idOrIds: string | string[]): Selection {
    return this.entities(idOrIds, ['Edge']);
  }

  vertices(idOrIds: string | string[]): Selection {
    return this.entities(idOrIds, ['Vertex']);
  }

  /**
   * Marks, curves on faces that bound nothing, by id, such as `Mark(2v1)`, or the lines of threads
   * a part records, by the thread's id, such as `Thread(4v1)`.
   */
  marks(idOrIds: string | string[]): Selection {
    return this.entities(idOrIds, ['Mark', 'Thread']);
  }

  /** The entities `features.json` gives a name, for this instance's part. */
  feature(name: string): Selection {
    const part = this.data().part;
    const found = this.owner
      .features(this.modelName)
      .find((f) => f.name === name && (!f.part || f.part === part));
    if (!found) {
      throw new ViewerError('NotFound', `no feature ${name} for ${part}`);
    }
    const lookup = this.owner.transferSelections?.(this.modelName);
    return new Selection(
      this,
      found.ids.map((id) => lookup?.record(this.path, id) ?? id),
    );
  }

  async info(): Promise<Record<string, number | string>> {
    this.assertCurrent();
    return this.owner.info(this.modelName, this.path, []);
  }

  /** The `show` group the part was in, for a model read from a transfer file. */
  get group(): string | undefined {
    return this.data().group;
  }

  /** The groups the part is in, the outermost first, for a model read from a transfer file. */
  get groups(): string[] {
    return this.data().groups ?? [];
  }

  /** Transfer tree references for `groups`, in the same order. */
  get groupRefs(): string[] {
    return this.data().groupRefs ?? [];
  }

  /** The portable reference to this part placement, when the model has one. */
  get occurrenceRef(): OccurrenceRef | undefined {
    this.assertCurrent();
    return this.data().occurrenceRef;
  }

  /** The shared body index within a transfer model. */
  get body(): number | undefined {
    return this.data().body;
  }

  /** The ids of the faces drawn, in key order. */
  get faceIds(): string[] {
    if (this.owner.displayOnly?.(this.modelName)) return [];
    return [...this.drawn().keys()].map(
      (id) => this.owner.transferSelections?.(this.modelName)?.stable(this.path, id) ?? id,
    );
  }

  /** The ids of the edges drawn, in key order. */
  get edgeIds(): string[] {
    if (this.owner.displayOnly?.(this.modelName)) return [];
    this.assertCurrent();
    return this.owner
      .drawnEdgeIds(this.modelName, this.data().part ?? this.name)
      .map((id) => this.owner.transferSelections?.(this.modelName)?.stable(this.path, id) ?? id);
  }

  /**
   * The middle of a face's drawn points, or of every face's when `id` is left out, placed where
   * this instance is. `undefined` when nothing of it is drawn.
   */
  centre(id?: string): [number, number, number] | undefined {
    if (id !== undefined) this.requireIdentity();
    const faces = this.drawn();
    const lists =
      id === undefined
        ? [...faces.values()]
        : [
            faces.get(this.owner.transferSelections?.(this.modelName)?.record(this.path, id) ?? id),
          ].filter((f) => f !== undefined);
    const sum = [0, 0, 0];
    let count = 0;
    for (const points of lists) {
      for (let i = 0; i < points.length; i += 3) {
        sum[0] += points[i];
        sum[1] += points[i + 1];
        sum[2] += points[i + 2];
        count += 1;
      }
    }
    if (count === 0) {
      return undefined;
    }
    const [x, y, z] = sum.map((v) => v / count);
    const m = this.data().location ?? [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    return [
      m[0] * x + m[4] * y + m[8] * z + m[12],
      m[1] * x + m[5] * y + m[9] * z + m[13],
      m[2] * x + m[6] * y + m[10] * z + m[14],
    ];
  }

  /** The box of the drawn points, placed where this instance is; a fit target for the camera. */
  bounds(): { min: [number, number, number]; max: [number, number, number] } {
    const m = this.data().location ?? [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    const min: [number, number, number] = [Infinity, Infinity, Infinity];
    const max: [number, number, number] = [-Infinity, -Infinity, -Infinity];
    for (const points of this.drawn().values()) {
      for (let i = 0; i < points.length; i += 3) {
        const [x, y, z] = [points[i], points[i + 1], points[i + 2]];
        for (let k = 0; k < 3; k += 1) {
          const v = m[k] * x + m[4 + k] * y + m[8 + k] * z + m[12 + k];
          min[k] = Math.min(min[k], v);
          max[k] = Math.max(max[k], v);
        }
      }
    }
    return min[0] <= max[0] ? { min, max } : { min: [0, 0, 0], max: [0, 0, 0] };
  }

  private drawn(): ReadonlyMap<string, Float32Array> {
    this.assertCurrent();
    return this.owner.drawnFaces(this.modelName, this.data().part ?? this.name);
  }
}

/** A list of instances, with `style` for all of them. */
export type InstanceList = Instance[] & {
  style(): Array<StyleRead | undefined>;
  style(options: Record<string, unknown> | null): InstanceList;
  style(options?: Record<string, unknown> | null): InstanceList | Array<StyleRead | undefined>;
};

function instanceList(items: Instance[]): InstanceList {
  function style(): Array<StyleRead | undefined>;
  function style(options: Record<string, unknown> | null): InstanceList;
  function style(
    options?: Record<string, unknown> | null,
  ): InstanceList | Array<StyleRead | undefined>;
  function style(
    options?: Record<string, unknown> | null,
  ): InstanceList | Array<StyleRead | undefined> {
    if (options === undefined) {
      return items.map((i) => i.style());
    }
    for (const item of items) {
      item.style(options);
    }
    return list;
  }
  const list: InstanceList = Object.assign(items, { style });
  return list;
}

/** One placed use of a part row in a model loaded from a split transfer index. */
export type PartUse = {
  /** Part-to-world 4x4 matrix in column order (excluding per-body placement). */
  readonly matrix: readonly number[];
  /** The drawn body instances that belong to this placement, in leaf order. */
  readonly instances: readonly Instance[];
};

/** One golf model. Its styles apply to every node and instance in it that does not set its own. */
export class Model extends Styled {
  readonly name: string;
  readonly owner: ModelHost;
  protected readonly modelName: string;
  protected readonly token: ModelOwnerToken;
  /** Resolves one saved entity without changing the view. */
  resolveSelection(value: import('../transfer/selection.ts').SavedSelection): Selection {
    this.assertCurrent();
    const lookup = this.owner.transferSelections?.(this.name);
    if (!lookup) throw new ViewerError('NotFound', 'no saved selection data');
    const { path, record } = lookup.resolve(value);
    return new Selection(this.instance(path), [record], this.owner.geometryRevision(this.name));
  }

  /** Finds all rendered owners of a saved part placement in this model. */
  resolveOccurrence(reference: OccurrenceRef): Instance[] {
    this.assertCurrent();
    return this.owner
      .nodes(this.name)
      .filter((node) => node.occurrenceRef && sameOccurrence(node.occurrenceRef, reference))
      .map((node) => this.instance(node.path));
  }

  /**
   * The placements of part row `row` in leaf order for a model loaded from a split transfer index;
   * `undefined` for models loaded from a whole transfer file or another source. Each entry holds
   * the placement's part-to-world 4x4 matrix (column order) and its drawn body instances.
   */
  partUses(row: number): PartUse[] | undefined {
    this.assertCurrent();
    const uses = this.owner.partUses(this.name, row);
    if (uses === undefined) return undefined;
    return uses.map((use) => ({
      matrix: [...use.matrix],
      instances: use.paths.map((path) => this.instance(path)),
    }));
  }

  get tokenValue(): ModelOwnerToken {
    return this.token;
  }
  /** The transfer file's display record, or null for models from other sources. */
  readonly display: DisplayRecord | null;

  constructor(owner: ModelHost, name: string, display: DisplayRecord | null = null) {
    super();
    this.owner = owner;
    this.name = name;
    this.modelName = name;
    this.token = owner.ownerToken(name);
    this.display = display;
  }

  protected targets() {
    this.assertCurrent();
    return [{ path: '' }];
  }

  /**
   * Applies a transfer change file to a model loaded from a transfer file: only the faces and edges
   * it removes and adds are redrawn.
   */
  applyChange(source: string | URL | ArrayBuffer | Uint8Array | Blob): Promise<void> {
    this.assertCurrent();
    return this.owner.applyChange(this.name, source, this.token);
  }

  /**
   * The box of the model's drawn instances, placed and moved by their styles; `null` if it draws
   * nothing, as when it is hidden. A fit target for the camera.
   */
  bounds(): Box | null {
    this.assertCurrent();
    return this.owner.boundsOf(this);
  }

  /**
   * Hides the whole model over any style, as `Node.hidden` hides a node. The model stays loaded:
   * showing it again draws it at once, with no new load. A page that switches between models, such
   * as versions of a part, loads each once and hides the others.
   */
  get hidden(): boolean {
    this.assertCurrent();
    return this.owner.styles.isHidden(this.name, '');
  }

  set hidden(on: boolean) {
    this.assertCurrent();
    if (this.hidden === on) return;
    this.owner.styles.setHidden(this.name, '', on);
    this.owner.visibilityChanged(this.name, ['']);
    this.owner.restyle(this.name);
  }

  /** Forces the whole model to draw over its styles, unless it is hidden. */
  get shown(): boolean {
    this.assertCurrent();
    return this.owner.styles.isShown(this.name, '');
  }

  set shown(on: boolean) {
    this.assertCurrent();
    if (this.shown === on) return;
    this.owner.styles.setShown(this.name, '', on);
    this.owner.visibilityChanged(this.name, ['']);
    this.owner.restyle(this.name);
  }

  /** The node or instance at a path. */
  node(path: string): Node | Instance {
    this.assertCurrent();
    const data = this.owner.nodes(this.name).find((n) => n.path === path);
    if (!data) {
      throw new ViewerError('NotFound', `model ${this.name} has no node ${path}`);
    }
    return data.kind === 'instance' ? new Instance(this, path) : new Node(this, path);
  }

  get children(): Array<Node | Instance> {
    this.assertCurrent();
    return this.owner
      .nodes(this.name)
      .filter((n) => n.parent === '')
      .map((n) => this.node(n.path));
  }

  /** The first node with a name, depth first; an instance when the name is a part's. */
  find(name: string): Node | Instance | undefined {
    this.assertCurrent();
    const nodes = this.owner.nodes(this.name).filter((n) => n.name === name);
    const best = nodes.find((n) => n.kind === 'instance') ?? nodes[0];
    return best && this.node(best.path);
  }

  /** Every instance with a name. */
  findAll(name: string): InstanceList {
    this.assertCurrent();
    return instanceList(
      this.owner
        .nodes(this.name)
        .filter((n) => n.name === name && n.kind === 'instance')
        .map((n) => new Instance(this, n.path)),
    );
  }

  instance(path: string): Instance {
    const node = this.node(path);
    if (!(node instanceof Instance)) {
      throw new ViewerError('NotFound', `${path} in model ${this.name} is not an instance`);
    }
    return node;
  }

  /** Every instance of a definition, by its name or its golf part. */
  instancesOf(part: string | GolfPart): InstanceList {
    this.assertCurrent();
    const name = typeof part === 'string' ? part : this.owner.definitionName(this.name, part);
    return instanceList(
      this.owner
        .nodes(this.name)
        .filter((n) => n.kind === 'instance' && (n.definition ?? n.part) === name)
        .map((n) => new Instance(this, n.path)),
    );
  }

  traverse(fn: (node: Node | Instance) => void): void {
    for (const child of this.children) {
      child.traverse(fn);
    }
  }

  /** Replaces a definition in every instance of it. */
  async replace(part: string | GolfPart, edited: unknown): Promise<this> {
    this.assertCurrent();
    const definition = typeof part === 'string' ? part : this.owner.definitionName(this.name, part);
    if (!definition) {
      throw new ViewerError('NotFound', `model ${this.name} does not show that part`);
    }
    await this.owner.replaceModel(this.name, this.token, definition, edited);
    return this;
  }

  async info(): Promise<Record<string, number | string>> {
    this.assertCurrent();
    const parts = new Set(this.owner.nodes(this.name).map((n) => n.definition ?? n.part));
    parts.delete(undefined);
    return { name: this.name, parts: parts.size, nodes: this.owner.nodes(this.name).length };
  }

  /**
   * Takes the model out of the viewer and frees its memory. To stop drawing a model that may be
   * shown again, set `hidden` instead. A model that golf's kernel has read, for a measurement or a
   * script, is also dropped from the kernel, which needs golf's WASM beside `cinema.js`. A model
   * the kernel never read is removed without it.
   */
  remove(): Promise<void> {
    this.assertCurrent();
    return this.owner.removeModel(this.name, this.token);
  }
}

styleProperties(Model);

/** Returns the identity captured when the model wrapper was made. */
export function ownerOf(model: Model): ModelOwnerToken {
  return model.tokenValue;
}

/** A script running in the kernel: one method per export, its model, and `remove()`. */
export type Script = {
  readonly model: Model;
  remove(): Promise<void>;
  [method: string]: unknown;
};
