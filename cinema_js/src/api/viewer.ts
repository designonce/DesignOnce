// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `createViewer` and the `Viewer` (DESIGN.md §5). The viewer keeps the page's side of each model it
// shows: styles, the camera and events. The kernel session keeps the trees and meshes; the drawing
// layer, behind `RenderPort`, draws them.

import { Camera, cameraState, type FitTarget } from '../core/camera.ts';
import { type ColorInput, parseColor } from '../core/color.ts';
import { CSS_COLORS } from '../core/css-colors.ts';
import { invalid, ViewerError } from '../core/errors.ts';
import type { HomeStep } from '../core/home.ts';
import { look } from '../core/look.ts';
import { moved } from '../core/move.ts';
import { schemeAction } from '../core/navigation.ts';
import { checkOptions, defaultOptions, type ViewerOptions } from '../core/options.ts';
import { SELECTION_KEYS } from '../core/placement-keys.ts';
import { project } from '../core/projection.ts';
import type { Shape } from '../core/shapes.ts';
import { StyleTable } from '../core/style.ts';
import { toVec3, Vec3, type Vec3Input } from '../core/vec3.ts';
import type { Box, ViewName } from '../core/views.ts';
import {
  type GolfLocation,
  type GolfModule,
  type GolfPart,
  snapshot,
} from '../kernel/golf-types.ts';
import type { InspectReport } from '../kernel/inspect.ts';
import type { LoadResult } from '../kernel/load.ts';
import type { BodyChanges } from '../kernel/mesh.ts';
import type { RequestKind } from '../kernel/protocol.ts';
import { locationMatrix, type TreeNodeData } from '../kernel/tree.ts';
import { kernelDir } from '../kernel/wasm-loader.ts';
import type { BoxFace, ScreenBox } from '../render/pick.ts';
import type { ReferenceGizmo } from '../render/reference-gizmos.ts';
import { replayOwned } from '../transfer/ownership.ts';
import {
  idText,
  instanceColours,
  isTransfer,
  markLines,
  modelEvents,
  readTransfer,
  type TransferModel,
} from '../transfer/read.ts';
import type { Hint, HintOptions } from '../ui/controls-hint.ts';
import { Annotation, type AnnotationOptions } from './annotation.ts';
import {
  type ArcDatum,
  Datum,
  type DatumOptions,
  type LineDatum,
  type MeshDatum,
  type PlaneDatum,
  type PointDatum,
} from './datum.ts';
import {
  Events as EventList,
  type Events,
  type ViewerEvent,
  type ViewerEventName,
} from './events.ts';
import { pageGolf, usePageGolfBase } from './golf.ts';
import { GROUP_COLOURS, type GroupColour, groupHex } from './groups.ts';
import { checkKeyframes, type Keyframe, sampleKeyframes } from './keyframes.ts';
import { type LinkOptions, link, unlinkViewer } from './link.ts';
import {
  Instance,
  Model,
  type ModelHost,
  Node,
  readStyle,
  type Script,
  Selection,
  type Styled,
} from './model.ts';
import { type Navigation, PageNavigation, reducedMotion } from './navigation.ts';
import type { CubeActions, EdgeGroup, Hit, InstanceStyle, PortInput, RenderPort } from './port.ts';
import { referenceSize } from './reference-size.ts';
import { ReferenceTool } from './reference-tool.ts';
import { References } from './references.ts';
import { Section, type SectionHost, type SectionOptions } from './section.ts';
import { endSession, type Session, type SessionEvent, sessionFor } from './session.ts';
import { type Feature, fetchSidecars, isObj, readSource } from './sources.ts';
import { SummaryRegion, summarise } from './summary.ts';
import { Tour, type TourOptions, type TourStep } from './tour.ts';

/** The model that `viewer.show` puts the page's own parts in. */
const SHOWN = 'shown';

/** A hit as the API gives it. */
export type ViewerHit = Omit<Hit, 'point'> & { point: Vec3 };

/** What a viewer can be made with besides its options: a session and a drawing layer. */
export type ViewerParts = {
  session?: Session;
  port?: (element: HTMLElement) => RenderPort;
};

let browserPort: ((element: HTMLElement) => RenderPort) | undefined;

/** Reads an OBJ file into the tree and bodies the scene takes; `index.ts` sets it (Three.js). */
type ObjReader = (
  model: string,
  bytes: Uint8Array,
) => { nodes: TreeNodeData[]; bodies: BodyChanges[] };
let objReader: ObjReader | undefined;

/** Sets the OBJ reader; `index.ts` does this, so Node code never loads Three.js's OBJ loader. */
export function useObjReader(read: ObjReader): void {
  objReader = read;
}

/** Sets the browser's drawing layer; `index.ts` does this, so Node code never loads WebGL. */
export function useBrowserPort(make: (element: HTMLElement) => RenderPort): void {
  browserPort = make;
}

/** Makes a viewer in an element. */
export function createViewer(
  element: HTMLElement,
  options: Partial<ViewerOptions> = {},
  parts: ViewerParts = {},
): Viewer {
  return new Viewer(element, options, parts);
}

export interface Viewer extends ViewerOptions {
  /** The model of the page's own parts. */
  readonly shown: Model;
}

// biome-ignore lint/suspicious/noUnsafeDeclarationMerging: the interface gives the types of the option properties, which the loop at the end of this file defines on the prototype.
export class Viewer implements ModelHost, SectionHost {
  readonly camera: Camera;
  readonly references = new References();
  readonly referenceTool: ReferenceTool;
  /** The view-cube inspection tool. */
  get measureTool(): { on: boolean } {
    const port = this.port;
    return {
      get on() {
        return port.isMeasureActive?.() ?? false;
      },
      set on(value: boolean) {
        port.setMeasureActive?.(value);
      },
    };
  }
  private readonly stopReferenceUi: () => void;
  private activeReference: string | null = null;
  private lastPlacedReference: string | null = null;
  private readonly stopReferences: () => void;
  readonly styles = new StyleTable();
  readonly colorNames = CSS_COLORS;
  private options: ViewerOptions;
  private readonly session: Session;
  private readonly port: RenderPort;
  private readonly events: Events;
  private readonly showing = new Set<string>();
  /** Restyles not sent yet, by model: the bodies to send and each instance's duration. */
  private readonly pendingStyles = new Map<
    string,
    { bodies: Set<string> | 'all'; durations: Map<string, number> }
  >();
  private readonly bodies = new Map<string, Set<string>>();
  private readonly instanceIndices = new WeakMap<
    TreeNodeData[],
    { bodies: Map<string, TreeNodeData[]>; paths: Map<string, TreeNodeData[]> }
  >();
  private readonly partColors = new Map<string, string>();
  private readonly featureLists = new Map<string, Feature[]>();
  private readonly stop: () => void;
  private disposed = false;
  private readonly element: HTMLElement;
  /** Follows the system's colour scheme while the theme is `auto`. */
  private readonly onScheme = () => {
    if (this.options.theme === 'auto' && !this.disposed) {
      this.port.setBackground(this.backgroundColor());
      this.port.setTheme(this.themeName());
    }
  };
  private warnedThree = false;
  /** The sections `addSection` made, in order. */
  private readonly sectionList: Section[] = [];
  /** What is selected, in the order it was selected. */
  private selected: SelectionItem[] = [];
  private currentGroup: GroupColour = 'orange';
  private hoveredFace: SelectionItem | null = null;
  private hoverPosition: { x: number; y: number } | null = null;
  private hoverFrame = false;
  private boxFrame = false;
  private readonly pressed = new Set<number>();
  /** The face under an idle pointer in the select scheme. */
  get hovered(): SelectionItem | null {
    return this.hoveredFace;
  }

  private showHover(face: SelectionItem | null): void {
    if (
      face &&
      this.hoveredFace &&
      sameItem(face, this.hoveredFace) &&
      face.group === this.hoveredFace.group
    )
      return;
    if (!face && !this.hoveredFace) return;
    this.hoveredFace = face;
    this.port.setHover(
      face?.entity ? { model: face.model, path: face.path, faceId: face.entity } : null,
      groupHex(this.group),
    );
  }

  private hoverMove(input: Extract<PortInput, { id: number }>): void {
    const active =
      this.options.scheme === 'select' &&
      !this.referenceTool.on &&
      !this.measureTool.on &&
      !this.port.referenceGizmoBusy?.() &&
      input.device === 'mouse' &&
      input.button === -1 &&
      !this.pressed.size &&
      !this.boxDrag;
    if (!active) this.showHover(null);
    if (!active && !this.events.has('hover')) {
      this.hoverPosition = null;
      return;
    }
    this.hoverPosition = { x: input.x, y: input.y };
    if (this.hoverFrame) return;
    this.hoverFrame = true;
    this.port.animate(() => {
      this.hoverFrame = false;
      const position = this.hoverPosition;
      this.hoverPosition = null;
      if (!position || this.disposed) return false;
      const rect = this.port.rect();
      const hits = this.pickAt({ clientX: rect.left + position.x, clientY: rect.top + position.y });
      if (this.events.has('hover')) this.events.emit('hover', { hits });
      if (
        this.options.scheme === 'select' &&
        !this.referenceTool.on &&
        !this.measureTool.on &&
        !this.port.referenceGizmoBusy?.() &&
        !this.pressed.size &&
        !this.boxDrag
      ) {
        const hit = hits.find((h) => h.kind === 'face');
        this.showHover(
          hit ? { model: hit.model, path: hit.instance, entity: hit.id, group: this.group } : null,
        );
      } else this.showHover(null);
      return false;
    });
  }
  /** A left press that may become a selection box: where it started and is now, in CSS pixels. */
  private boxDrag: {
    id: number;
    start: [number, number];
    end: [number, number];
    add: boolean;
    active: boolean;
    modifiers: { ctrlKey: boolean; altKey: boolean; metaKey: boolean };
  } | null = null;
  /** Counts the changes that can move the box of everything shown: see `bounds`. */
  private boundsVersion = 0;
  private boundsKept: { key: string; box: Box | null } | undefined;
  /** The tours added and not removed: removed with the viewer. */
  private readonly tours = new Set<Tour>();
  /** The hidden summary for screen readers. */
  private readonly summaryRegion: SummaryRegion;
  private summaryQueued = false;
  /** The one plane `setSection` sets for every model, with no cap. */
  private viewerPlane: number[] | null = null;
  private warnedSections = false;
  private cameraMoved = false;
  private automaticFit = false;
  private trackingCamera = false;
  private fitBox: Box | undefined;
  private fitAspect: number | undefined;
  private readonly layout: ResizeObserver | undefined;
  /** The controls, the eased moves and the home steps (the `controls` option turns input off). */
  private navigation: Navigation;

  constructor(element: HTMLElement, options: Partial<ViewerOptions>, parts: ViewerParts) {
    this.element = element;
    this.summaryRegion = new SummaryRegion(element);
    this.options = checkOptions(options, defaultOptions, true);
    if (this.options.kernel === 'page' && this.options.assets) {
      usePageGolfBase(kernelDir(this.options.assets.kernelBaseUrl));
    }
    this.session = parts.session ?? sessionFor(this.options.kernel, this.options.assets);
    this.session.users += 1;
    this.events = new EventList(this);
    const make = parts.port ?? browserPort;
    if (!make) {
      endSession(this.session);
      throw new ViewerError(
        'CapabilityMissing',
        'no drawing layer: import the viewer from cinema.js',
      );
    }
    this.port = make(element);
    this.port.onSectionMove?.((index, plane) => this.sectionMoved(index, plane));
    this.port.onContext?.((lost) =>
      this.events.emit('warning', {
        message: lost
          ? 'the browser took the WebGL context away; the view is drawn again when it gives it back'
          : 'the WebGL context is back, and the view is drawn again',
      }),
    );
    this.camera = new Camera({ view: 'iso', fit: false });
    this.camera.attach({
      bounds: (target) => this.bounds(target),
      aspect: () => {
        const r = this.port.rect();
        return r.width / Math.max(1, r.height);
      },
      upAxis: () => this.options.upAxis,
      changed: () => {
        if (this.trackingCamera && !this.automaticFit) this.cameraMoved = true;
        this.port.setCamera(cameraState(this.camera));
        this.events.emit('camerachange', { camera: this.camera });
      },
    });
    this.port.setCamera(cameraState(this.camera));
    this.referenceTool = new ReferenceTool({
      camera: this.camera,
      port: this.port,
      references: this.references,
      group: () => this.group,
      bounds: () => this.bounds(),
      beforePick: () => this.sendStyles(),
      onChanged: () => this.port.refreshReferenceUi?.(),
      onEnabled: () => {
        this.port.setMeasureActive?.(false);
        this.endBox(false);
        this.hoverPosition = null;
        this.showHover(null);
      },
    });
    this.stopReferences = this.references.onChange(() => {
      const list = this.references.list();
      if (this.activeReference && !list.some((r) => r.name === this.activeReference))
        this.activeReference = null;
      const last = list.at(-1);
      if (last?.name !== this.lastPlacedReference) {
        this.lastPlacedReference = last?.name ?? null;
        if (last?.kind === 'axis' || last?.kind === 'plane') this.activeReference = last.name;
      }
      if (this.port.setReferenceCandidates) {
        const size = referenceSize(this.bounds());
        this.port.setReferenceCandidates(
          list.flatMap((r): ReferenceGizmo[] =>
            r.kind === 'axis'
              ? [{ name: r.name, kind: r.kind, origin: r.anchor, normal: r.direction, size }]
              : r.kind === 'plane'
                ? [{ name: r.name, kind: r.kind, origin: r.origin, normal: r.normal, size }]
                : [],
          ),
        );
      }
      this.showReferenceGizmo();
    });
    this.port.onReferenceGizmoBusyChange?.(() => {
      if (this.port.referenceGizmoBusy?.()) {
        this.hoverPosition = null;
        this.showHover(null);
      }
    });
    this.port.onReferencePreview?.(
      (name, origin, normal) => this.referenceTool.previewReference(name, origin, normal),
      () => this.referenceTool.clearReferencePreview(),
    );
    this.port.onReferenceMove?.((name, origin, normal, mode) => {
      const reference = this.references.list().find((r) => r.name === name);
      if (reference?.kind === 'axis') {
        this.references.update(name, { direction: normal });
      } else if (reference?.kind === 'plane') {
        const old = reference.origin;
        const length = Math.hypot(...normal);
        if (!length) return;
        const unit = normal.map((v) => v / length) as Vec3;
        const distance =
          mode === 'rotate' ? 0 : unit.reduce((sum, v, i) => sum + v * (origin[i] - old[i]), 0);
        this.references.update(name, {
          normal: new Vec3(...unit),
          origin: new Vec3(...old.map((v, i) => v + distance * unit[i])),
        });
      }
      // TransformControls still reports dragging during its mouseUp callback. Sync the proxy
      // after the callback returns, without publishing another store revision.
      queueMicrotask(() => this.showReferenceGizmo());
    });
    this.port.setBackground(this.backgroundColor());
    this.port.setTheme(this.themeName());
    this.port.setViewerControls?.(this.options);
    this.port.setReferenceUi?.({
      tool: this.referenceTool,
      references: this.references,
      group: () => this.group,
      choose: (colour) => {
        this.group = colour;
      },
      hasSelection: () => this.selected.length > 0,
    });
    this.stopReferenceUi = this.references.onChange(() => this.port.refreshReferenceUi?.());
    this.port.onThemeRequest((theme) => this.set({ theme }));
    this.port.setInspector((faces, options) => this.request('inspectFaces', { faces, options }));
    this.port.setMeasure(this.options.measure);
    this.port.onMeasureActive?.((on) => {
      if (on) {
        this.referenceTool.on = false;
        // A datum's gizmo would take clicks meant for measuring.
        this.activeReference = null;
        this.showReferenceGizmo();
      }
      this.endBox(false);
      this.hoverPosition = null;
      this.showHover(null);
      for (const model of new Set(this.selected.map((item) => item.model))) this.restyle(model);
    });
    this.refreshParts();
    globalThis
      .matchMedia?.('(prefers-color-scheme: dark)')
      .addEventListener('change', this.onScheme);
    this.port.setViewCube(this.options.viewCube, this.camera, this.cubeActions());
    this.port.onInput((input) => this.onInput(input));
    this.stop = this.session.listen((event) => this.onSession(event));
    this.navigation = this.makeNavigation();
    this.trackingCamera = true;
    if (
      globalThis.ResizeObserver &&
      typeof HTMLElement !== 'undefined' &&
      element instanceof HTMLElement
    ) {
      this.layout = new ResizeObserver(() => this.fitWhileUntouched());
      this.layout.observe(element);
    }
  }

  private showReferenceGizmo(): void {
    const r = this.references.list().find((ref) => ref.name === this.activeReference);
    this.port.setReferenceGizmos?.(
      r?.kind === 'axis'
        ? [{ name: r.name, kind: r.kind, origin: r.anchor, normal: r.direction }]
        : r?.kind === 'plane'
          ? [{ name: r.name, kind: r.kind, origin: r.origin, normal: r.normal }]
          : [],
    );
  }

  /** The controls, run in TypeScript from the page's input. */
  private makeNavigation(): Navigation {
    return new PageNavigation({
      camera: this.camera,
      port: this.port,
      options: () => this.options,
      bounds: () => this.bounds(),
      beforePick: () => this.sendStyles(),
    });
  }

  // Options.

  /** Sets options; a bad option changes nothing. */
  set(options: Partial<ViewerOptions>): this {
    this.check();
    const next = checkOptions(options, this.options, false);
    const before = this.options;
    this.options = next;
    if (next.scheme !== 'select') {
      this.hoverPosition = null;
      this.showHover(null);
    }
    if (next.theme !== before.theme) this.events.emit('themechange', { theme: this.themeName() });
    if (next.background !== before.background || next.theme !== before.theme) {
      this.port.setBackground(this.backgroundColor());
      this.port.setTheme(this.themeName());
    }
    if (next.measure !== before.measure) {
      this.port.setMeasure(next.measure);
    }
    if (next.partsList !== before.partsList) this.refreshParts();
    if (next.modelColours !== before.modelColours || next.theme !== before.theme) {
      for (const model of this.showing) this.restyle(model);
    }
    this.navigation.setControls(next);
    if (next.xraySelect !== before.xraySelect || next.inclusiveSelect !== before.inclusiveSelect) {
      this.port.refreshReferenceUi?.();
      if (this.boxDrag?.active) this.previewBox();
    }
    if (
      next.scheme !== before.scheme ||
      next.selectOnClick !== before.selectOnClick ||
      next.ruler !== before.ruler ||
      next.rulerUnit !== before.rulerUnit ||
      next.grid !== before.grid ||
      next.upAxis !== before.upAxis
    ) {
      this.port.setViewerControls?.(next);
    }
    if (next.viewCube !== before.viewCube) {
      this.port.setViewCube(next.viewCube, this.camera, this.cubeActions());
    }
    return this;
  }

  /** The options in effect. */
  get settings(): Readonly<ViewerOptions> {
    return this.options;
  }

  /** Adds a control hint. Change or remove it through the returned handle. */
  addHint(options: HintOptions): Hint {
    this.check();
    return this.port.addHint?.(options) ?? { set() {}, remove() {} };
  }

  // Models.

  /** Every model this viewer shows. */
  get models(): Model[] {
    return [...this.showing].map((name) => new Model(this, name));
  }

  /** The model of the page's own parts. */
  get shownModel(): Model {
    return new Model(this, SHOWN);
  }

  /** Shows a part under a name; the same name again replaces it, as a live edit. */
  async show(
    part: unknown,
    name: string,
    options: {
      model?: string;
      color?: ColorInput;
      group?: string;
      at?: Array<GolfLocation | number[]>;
    } = {},
  ): Promise<Model> {
    this.check();
    if (typeof name !== 'string' || name === '') {
      throw invalid('name', 'needs a non-empty string');
    }
    const model = options.model ?? SHOWN;
    const color =
      options.color === undefined ? undefined : parseColor(options.color, 'color', this.colorNames);
    const saved = part instanceof Uint8Array ? undefined : snapshot(part as GolfPart);
    let sent = saved ?? part;
    try {
      let at: Array<GolfLocation | number[]> | undefined = options.at;
      if (this.session.mode === 'worker') {
        sent = await this.toBytes(sent);
        at = at?.map((l) => (Array.isArray(l) ? l : locationMatrix(l)));
      }
      if (color) {
        this.partColors.set(`${model}\u0000${name}`, color);
      }
      this.showing.add(model);
      await this.request('show', {
        model,
        name,
        part: sent,
        options: { color, group: options.group, at },
      });
      return new Model(this, model);
    } finally {
      saved?.free();
    }
  }

  /**
   * Shows `a` with `b` taken away, where both are drawn (their placements and their `position`
   * and `rotation` styles), as golf's Boolean `cut`: a part named `options.name` (`a-minus-b` by
   * default) of the model `options.model` (`comparison` by default). `a` and `b` stay as they are;
   * a page can hide them with a style. Needs golf parts: models from golf code, STEP or STL.
   */
  difference(
    a: Instance,
    b: Instance,
    options: { name?: string; model?: string } = {},
  ): Promise<Model> {
    return this.combine(
      'difference',
      a,
      b,
      options.model,
      options.name ?? `${a.name}-minus-${b.name}`,
    );
  }

  /** Shows what `a` and `b` share, where both are drawn, as golf's Boolean `intersect`. */
  intersection(
    a: Instance,
    b: Instance,
    options: { name?: string; model?: string } = {},
  ): Promise<Model> {
    return this.combine(
      'intersection',
      a,
      b,
      options.model,
      options.name ?? `${a.name}-and-${b.name}`,
    );
  }

  private async combine(
    op: 'difference' | 'intersection',
    a: Instance,
    b: Instance,
    model = 'comparison',
    name: string,
  ): Promise<Model> {
    this.check();
    if (!(a instanceof Instance) || !(b instanceof Instance)) {
      throw invalid(op, 'takes two instances');
    }
    const at = (i: Instance) => {
      const node = this.nodes(i.model.name).find((n) => n.path === i.path);
      const s = this.styles.resolve({ model: i.model.name, path: i.path });
      return {
        model: i.model.name,
        path: i.path,
        matrix: [
          ...moved(
            node?.partToWorld ?? node?.location ?? IDENTITY,
            s.position,
            s.rotation,
            node?.bodyToPart,
          ),
        ],
      };
    };
    // A model the Boolean makes is shown only if it is made.
    const had = this.showing.has(model);
    this.showing.add(model);
    try {
      await this.request('combine', { op, a: at(a), b: at(b), into: { model, name } });
    } catch (error) {
      if (!had && !this.session.models.has(model)) this.showing.delete(model);
      throw error;
    }
    return new Model(this, model);
  }

  /** Takes a part out of a model. */
  async remove(name: string, options: { model?: string } = {}): Promise<void> {
    this.check();
    await this.request('remove', { model: options.model ?? SHOWN, name });
  }

  /**
   * Loads a STEP, STL, OBJ or transfer file: a URL, bytes, or a `Blob`. A transfer file is drawn from
   * its meshes; by default the kernel then reads it in the background.
   */
  async load(source: string | URL | ArrayBuffer | Uint8Array | Blob): Promise<Model> {
    this.check();
    const { name, bytes } = await readSource(source);
    const stem = name.replace(/\.[^.]*$/, '') || 'model';
    let model = stem;
    for (let n = 2; this.session.models.has(model) || this.showing.has(model); n += 1) {
      model = `${stem}-${n}`;
    }
    if (isTransfer(bytes)) {
      const file = readTransfer(bytes);
      if (file.kind !== 'model') {
        throw invalid('load', `${name} is a change; give it to model.applyChange`);
      }
      this.showing.add(model);
      const { nodes, bodies, instances } = modelEvents(model, file.model);
      this.session.transfers.set(model, {
        name,
        bytes,
        changes: [],
        file: file.model,
        display: file.model.display,
        instances,
        colours: instanceColours(file.model, instances),
      });
      this.session.accept({ v: 1, kind: 'tree', payload: { model, nodes } });
      for (const body of bodies) {
        this.session.accept({ v: 1, kind: 'changes', payload: body });
        for (const message of body.warnings) {
          this.events.emit('warning', { message: `${model}: ${message}` });
        }
      }
      // The kernel reads the file now, in its worker, so the first measurement need not wait.
      if (this.options.preloadKernel)
        void this.sendTransfer(model).catch((error: Error) => {
          if (!this.disposed)
            this.events.emit('warning', {
              message: `${model}: the kernel could not read the file: ${error.message}`,
            });
        });
      return new Model(this, model, file.model.display ?? null);
    }
    if (isObj(name, bytes)) {
      if (!objReader) {
        throw new ViewerError(
          'CapabilityMissing',
          'OBJ files need the Three.js library, cinema.js',
        );
      }
      const { nodes, bodies } = objReader(model, bytes);
      this.showing.add(model);
      this.session.accept({ v: 1, kind: 'tree', payload: { model, nodes } });
      for (const body of bodies) {
        this.session.accept({ v: 1, kind: 'changes', payload: body });
      }
      this.fitWhileUntouched();
      return new Model(this, model);
    }
    this.showing.add(model);
    const result = await this.request<LoadResult>('load', { model, name, bytes });
    for (const message of result.warnings) {
      this.events.emit('warning', { message: `${model}: ${message}` });
    }
    if (typeof source === 'string' || source instanceof URL) {
      const sidecars = await fetchSidecars(String(source));
      this.featureLists.set(model, sidecars.features);
      for (const message of sidecars.warnings) {
        this.events.emit('warning', { message: `${model}: ${message}` });
      }
    }
    return new Model(this, model);
  }

  /** Runs a script (a URL, module text or a function) in the kernel. */
  async run(
    script: string | URL | ((golf: GolfModule, args: unknown) => unknown),
    options: { name?: string; args?: unknown; timeout?: number } = {},
  ): Promise<Script> {
    this.check();
    let text: string | undefined;
    let fn: string | undefined;
    let name = options.name;
    if (typeof script === 'function') {
      fn = script.toString();
      name ??= script.name || 'script';
    } else if (typeof script === 'string' && /\n|\bimport\b|\bexport\b/.test(script)) {
      text = script;
      name ??= 'script';
    } else {
      const url = new URL(String(script), globalThis.location?.href);
      const response = await fetch(url);
      if (!response.ok) {
        throw invalid('script', `${url} answered ${response.status}`);
      }
      text = await response.text();
      name ??= url.pathname.replace(/^.*\//, '').replace(/\.[^.]*$/, '') || 'script';
    }
    this.showing.add(name);
    const { exports } = await this.request<{ exports: string[] }>('run', {
      name,
      text,
      fn,
      args: options.args,
      timeout: options.timeout,
    });
    const model = new Model(this, name);
    const object: Record<string, unknown> = {
      model,
      remove: () => this.removeModel(name),
    };
    for (const exportName of exports) {
      object[exportName] = (...args: unknown[]) => this.request('call', { name, exportName, args });
    }
    return object as Script;
  }

  /** Shows a model that another viewer on the page shows. */
  add(model: Model): Model {
    this.check();
    this.showing.add(model.name);
    const state = this.session.models.get(model.name);
    for (const body of state?.bodies.keys() ?? []) {
      const change = this.session.wholeChange(model.name, body);
      if (change) {
        this.port.applyChanges(change);
        this.bodiesOf(model.name).add(body);
      }
    }
    this.placeAll(model.name);
    this.restyle(model.name);
    this.refreshParts();
    this.fitWhileUntouched();
    return new Model(this, model.name);
  }

  // Picking and measuring.

  /** Every hit under a pointer event, nearest first. */
  pickAt(event: { clientX: number; clientY: number }): ViewerHit[] {
    this.check();
    this.sendStyles();
    return this.port
      .pickAt(cameraState(this.camera), event.clientX, event.clientY)
      .map((hit) => this.viewerHit(hit));
  }

  private viewerHit(hit: Hit): ViewerHit {
    return { ...hit, point: new Vec3(...hit.point) };
  }

  /** Every hit along a ray, nearest first. */
  pickRay(origin: Vec3Input, direction: Vec3Input): ViewerHit[] {
    this.check();
    const o = toVec3(origin, 'origin').toArray();
    const d = toVec3(direction, 'direction').toArray();
    this.sendStyles();
    return this.port.pickRay(o, d).map((hit) => this.viewerHit(hit));
  }

  /** Where a point is on the page, in CSS pixels from the canvas's corner. */
  screenPosition(point: Vec3Input): { x: number; y: number; visible: boolean } {
    const p = toVec3(point, 'point').toArray();
    const state = cameraState(this.camera);
    const rect = this.port.rect();
    const { x, y, visible } = project(state, rect, p);
    return { x, y, visible };
  }

  /** golf's measurements of one selection or instance, or between two. */
  inspect(
    a: Instance | Selection,
    b?: Instance | Selection,
  ): Promise<{ values: Record<string, number>; report: InspectReport }> {
    this.check();
    return this.request('inspect', { a: refOf(a), b: b && refOf(b) });
  }

  /** Replaces a named overlay with shapes in model millimetres; null removes it. */
  setOverlay(name: string, shapes: readonly Shape[] | null): this {
    this.check();
    this.port.setOverlay(
      name,
      shapes?.map(
        (shape): Shape => ({
          ...shape,
          style: {
            ...shape.style,
            color: parseColor(shape.style.color, 'setOverlay color', CSS_COLORS),
            ...(shape.style.halo
              ? {
                  halo: {
                    ...shape.style.halo,
                    color: parseColor(shape.style.halo.color, 'setOverlay halo', CSS_COLORS),
                  },
                }
              : {}),
          },
        }),
      ) ?? null,
    );
    return this;
  }

  /** Adds a datum point: a dot at `position`, `diameter` CSS px across (8 by default). */
  addPoint(options: Omit<PointDatum, 'kind'>): Datum {
    return this.addDatum({ ...options, kind: 'point' });
  }

  /** Adds a datum line through two or more `points`, `width` CSS px wide, with optional arrows. */
  addLine(options: Omit<LineDatum, 'kind'>): Datum {
    return this.addDatum({ ...options, kind: 'line' });
  }

  /**
   * Adds a datum arc of `radius` about `centre`, turning `angle` degrees (360 by default) about
   * `normal`, from the direction of `start`.
   */
  addArc(options: Omit<ArcDatum, 'kind'>): Datum {
    return this.addDatum({ ...options, kind: 'arc' });
  }

  /** Adds a datum plane: a faint square `size` mm across (50 by default) at `origin`. */
  addPlane(options: Omit<PlaneDatum, 'kind'>): Datum {
    return this.addDatum({ ...options, kind: 'plane' });
  }

  /** Adds a datum mesh of triangles over `positions`. */
  addMesh(options: Omit<MeshDatum, 'kind'>): Datum {
    return this.addDatum({ ...options, kind: 'mesh' });
  }

  private addDatum(options: DatumOptions): Datum {
    this.check();
    return new Datum(
      {
        setOverlay: (name, shapes) => this.setOverlay(name, shapes),
        color: (value, where) => parseColor(value as ColorInput, where, CSS_COLORS),
      },
      options,
    );
  }

  /**
   * Adds a tour: steps, each with a view, a selection, styles, overlay shapes, a title and text.
   * `tour.go(0)` starts it.
   */
  addTour(steps: readonly TourStep[], options: TourOptions = {}): Tour {
    this.check();
    const tour = new Tour(
      {
        element: this.element,
        camera: this.camera,
        select: (targets) => this.select(targets),
        setOverlay: (name, shapes) => this.setOverlay(name, shapes),
        removed: (t) => this.tours.delete(t),
      },
      steps,
      options,
    );
    this.tours.add(tour);
    return tour;
  }

  /**
   * Animates the styles of `target` (an instance, node, model or selection) through `keyframes`,
   * each with `at` from 0 to 1, over `duration` ms, `repeat` times (`Infinity` to loop). Colours
   * must be `#rrggbb` here. Reduced motion shows the last keyframe at once. Gives `stop()`, which
   * leaves the styles where they are.
   */
  animate(
    target: Styled,
    keyframes: readonly Keyframe[],
    options: { duration: number; repeat?: number },
  ): { stop(): void } {
    this.check();
    const frames = checkKeyframes(keyframes);
    const duration = options?.duration;
    if (!(typeof duration === 'number' && duration > 0 && Number.isFinite(duration))) {
      throw invalid('animate.duration', 'needs ms above 0');
    }
    const repeat = options.repeat ?? 1;
    if (!(repeat >= 1)) throw invalid('animate.repeat', 'needs 1 or more, or Infinity');
    target.style({ ...sampleKeyframes(frames, 0), duration: 0 });
    let stopped = false;
    if (reducedMotion()) {
      target.style({ ...sampleKeyframes(frames, 1), duration: 0 });
      return { stop: () => {} };
    }
    let start: number | null = null;
    this.port.animate((now) => {
      if (stopped || this.disposed) return false;
      start ??= now;
      const runs = (now - start) / duration;
      const done = runs >= repeat;
      const t = done ? 1 : runs % 1;
      target.style({ ...sampleKeyframes(frames, t), duration: 0 });
      return !done;
    });
    return {
      stop: () => {
        stopped = true;
      },
    };
  }

  /** A note over the view, joined by a line to a model point, that follows the camera. */
  annotate(options: AnnotationOptions): Annotation {
    this.check();
    if (globalThis.getComputedStyle?.(this.element).position === 'static') {
      this.element.style.position = 'relative';
    }
    return new Annotation(
      {
        element: this.element,
        screenPosition: (point) => this.screenPosition(point as Vec3Input),
        onCamera: (listener) => this.on('camerachange', listener),
      },
      options,
    );
  }

  /** Draws every body's edges behind surfaces too, fainter, or stops. */
  setHiddenEdges(on: boolean): this {
    this.check();
    this.port.setHiddenEdges?.(on);
    return this;
  }

  /**
   * Cuts the view at the plane `[nx, ny, nz, d]`, keeping the side the normal points to, where
   * `n·p >= d`; `null` shows the models whole.
   */
  setSection(plane: readonly number[] | null): this {
    this.check();
    if (plane !== null) {
      const length = Math.hypot(plane[0], plane[1], plane[2]);
      if (plane.length !== 4 || !plane.every(Number.isFinite) || length === 0) {
        throw invalid('setSection', 'needs [nx, ny, nz, d] with a nonzero normal, or null');
      }
      this.viewerPlane = plane.map((v) => v / length);
    } else {
      this.viewerPlane = null;
    }
    this.sectionsChanged();
    return this;
  }

  /**
   * Adds a section: a plane that cuts the models it names (all by default), fills the cut of each
   * closed body with its cap colour, and can draw its plane. `setSection`'s plane cuts as well.
   */
  addSection(options: SectionOptions): Section {
    this.check();
    const section = new Section(this, options);
    this.sectionList.push(section);
    this.sectionsChanged();
    return section;
  }

  /** The sections `addSection` made, in order. */
  get sections(): Section[] {
    return [...this.sectionList];
  }

  /**
   * Selects models or nodes (every instance in them), instances, or faces, edges and vertices: in place
   * of the selection, or added to it with `{ add: true }`. `null` or `[]` clears it. A pick's hits
   * can be given as they are. Selected instances are outlined, and selected faces and edges drawn,
   * in the current group's colour, over their own styles; captures include it.
   */
  select(
    targets: Selectable | readonly Selectable[] | null,
    options: { add?: boolean } = {},
  ): void {
    this.check();
    const list = targets === null ? [] : Array.isArray(targets) ? targets : [targets as Selectable];
    if (list.length === 0) {
      this.clearSelection();
      return;
    }
    const items = list.flatMap((t) => selectionItems(t as Selectable));
    this.addToGroup(items, options.add ?? false);
  }

  /** The group used by new selections. */
  get group(): GroupColour {
    return this.currentGroup;
  }

  set group(colour: GroupColour) {
    if (!GROUP_COLOURS.includes(colour)) throw invalid('group', 'must be orange, green or blue');
    if (this.currentGroup === colour) return;
    this.currentGroup = colour;
    if (this.boxDrag?.active) this.previewBox();
    if (this.hoveredFace) this.showHover({ ...this.hoveredFace, group: colour });
    this.events.emit('selectionchange', {
      selection: this.selection,
      groups: this.groups,
      group: colour,
    });
    this.port.refreshReferenceUi?.();
    this.referenceTool.refreshPreview();
    for (const model of new Set(this.selected.map((item) => item.model))) this.restyle(model);
  }

  /** The most recent group containing the item, preferring the current group. */
  groupOf(item: Selectable): GroupColour | undefined {
    const items = selectionItems(item);
    const groups = items.map((target) => this.groupFor(target));
    return groups.includes(this.group) ? this.group : groups.find((colour) => colour !== undefined);
  }

  /** Nonempty groups, in colour order. */
  get groups(): Array<{
    colour: GroupColour;
    selection: Array<Model | Node | Instance | Selection>;
  }> {
    return GROUP_COLOURS.flatMap((colour) => {
      const selection = this.selected
        .filter((item) => item.group === colour)
        .flatMap((item) => this.selectionOf(item));
      return selection.length ? [{ colour, selection }] : [];
    });
  }

  /** What is selected: instances and nodes, and selections of faces, edges and vertices. */
  get selection(): Array<Model | Node | Instance | Selection> {
    return this.selected.flatMap((item) => this.selectionOf(item));
  }

  private selectionOf(item: SelectionItem): Array<Model | Node | Instance | Selection> {
    if (!this.showing.has(item.model) && !this.session.models.has(item.model)) return [];
    if (item.path === '') return [new Model(this, item.model)];
    try {
      const node = new Model(this, item.model).node(item.path);
      if (!item.entity) return [node];
      if (!(node instanceof Instance)) return [];
      const kind = item.entity.startsWith('Face')
        ? 'faces'
        : item.entity.startsWith('Edge')
          ? 'edges'
          : item.entity.startsWith('Mark')
            ? 'marks'
            : 'vertices';
      return [node[kind](item.entity)];
    } catch {
      return [];
    }
  }

  private groupFor(
    item: Pick<SelectionItem, 'model' | 'path' | 'entity'>,
  ): GroupColour | undefined {
    const matches = this.selected.filter((selected) => sameItem(selected, item));
    return (
      matches.find((selected) => selected.group === this.group)?.group ?? matches.at(-1)?.group
    );
  }

  private addToGroup(items: Array<Omit<SelectionItem, 'group'>>, add: boolean): void {
    const next = add
      ? [...this.selected]
      : this.selected.filter((item) => item.group !== this.group);
    for (const item of items) {
      if (!next.some((i) => i.group === this.group && sameItem(i, item))) {
        next.push({ ...item, group: this.group });
      }
    }
    this.setSelection(next);
  }

  /** Clears the selection. */
  clearSelection(): void {
    this.setSelection([]);
  }

  private setSelection(next: SelectionItem[]): void {
    const same =
      next.length === this.selected.length &&
      next.every((i, k) => sameItem(i, this.selected[k]) && i.group === this.selected[k].group);
    if (same) return;
    const models = new Set([...this.selected, ...next].map((i) => i.model));
    this.selected = next;
    this.refreshSummary();
    for (const model of models) {
      if (this.session.models.has(model) || this.showing.has(model)) this.restyle(model);
    }
    this.events.emit('selectionchange', {
      selection: this.selection,
      groups: this.groups,
      group: this.group,
    });
    this.port.refreshReferenceUi?.();
  }

  /** The group of a selected instance or one of its selected parents. */
  private outlineGroup(model: string, path: string): GroupColour | undefined {
    const matches = this.selected.filter(
      (i) =>
        !i.entity &&
        i.model === model &&
        (i.path === '' || i.path === path || path.startsWith(`${i.path}/`)),
    );
    return matches.find((i) => i.group === this.group)?.group ?? matches.at(-1)?.group;
  }

  /** The faces or edges of the instance at `path` that are selected. */
  private selectedEntities(
    model: string,
    path: string,
    kind: 'Face' | 'Edge' | 'Vertex' | 'Mark',
  ): string[] {
    return this.selected.flatMap((i) =>
      i.model === model && i.path === path && i.entity?.startsWith(kind) ? [i.entity] : [],
    );
  }

  /** See `SectionHost.sectionsChanged`. */
  sectionsChanged(): void {
    this.refreshSummary();
    if (this.disposed) return;
    const draws = [
      ...(this.viewerPlane
        ? [
            {
              plane: this.viewerPlane,
              models: null,
              cap: null,
              keepEdges: false,
              show: false,
              outline: null,
            },
          ]
        : []),
      ...this.sectionList.map((s) => s.draw()),
    ];
    if (this.port.setSections) {
      this.port.setSections(draws);
      return;
    }
    // A drawing layer with one plane for every model: the first such plane, and a warning for the
    // rest. A lone union section, as a render request with one plane makes, cuts every model there;
    // two or more are not drawn, since one of their planes alone would cut away too much.
    const unions = draws.filter((d) => d.union);
    const whole = draws.find((d) => d.models === null) ?? (unions.length === 1 ? unions[0] : null);
    this.port.setSection(whole ? whole.plane : null);
    const lost =
      draws.length > 1 ||
      draws.some(
        (d) =>
          d.models !== null ||
          d.cap !== null ||
          d.show ||
          d.outline !== null ||
          d.sliceOnly ||
          d.ghost,
      );
    if (lost && !this.warnedSections) {
      this.warnedSections = true;
      this.events.emit('warning', {
        message: 'this drawing layer draws one section plane for every model, with no cap',
      });
    }
  }

  /** A section's handle moved its plane: `index` counts `setSection`'s plane first, if there is one. */
  private sectionMoved(index: number, plane: number[]): void {
    const section = this.sectionList[index - (this.viewerPlane ? 1 : 0)];
    if (!section) return;
    section.set({ plane });
    this.events.emit('sectionchange', { section });
  }

  /** See `SectionHost.dropSection`. */
  dropSection(section: Section): void {
    const index = this.sectionList.indexOf(section);
    if (index >= 0) this.sectionList.splice(index, 1);
    this.sectionsChanged();
  }

  /** A PNG of the view, without the view cube and other tools. */
  capture(options: CaptureOptions = {}): Promise<Blob> {
    this.check();
    const format = options.format ?? 'png';
    if (format !== 'png' && format !== 'webp') {
      throw invalid('capture.format', "needs 'png' or 'webp'");
    }
    if (options.quality !== undefined && !(options.quality >= 0 && options.quality <= 1)) {
      throw invalid('capture.quality', 'needs a number from 0 to 1');
    }
    if (
      options.views !== undefined &&
      (!Array.isArray(options.views) || options.views.length === 0 || options.views.length > 64)
    ) {
      throw invalid('capture.views', 'needs 1 to 64 cameras or view names');
    }
    if (
      options.columns !== undefined &&
      !(Number.isInteger(options.columns) && options.columns >= 1)
    ) {
      throw invalid('capture.columns', 'needs a whole number above 0');
    }
    return this.captureWith(options, format);
  }

  private async captureWith(options: CaptureOptions, format: 'png' | 'webp'): Promise<Blob> {
    // Styles for this picture only: the style table is put back as it was afterwards.
    const snapshot = options.style ? this.styles.snapshot() : null;
    try {
      for (const { target, style } of options.style ?? []) {
        target.style({ ...style, duration: 0 });
      }
      this.sendStyles();
      const base = {
        width: options.width,
        height: options.height,
        dpr: options.dpr,
        background: options.background,
        alpha: options.alpha,
      };
      const rect = this.port.rect();
      const aspect = (options.width ?? rect.width) / Math.max(1, options.height ?? rect.height);
      if (!options.views && format === 'png') {
        return await this.port.capture({
          ...base,
          camera: options.camera && this.captureCamera(options.camera, aspect),
        });
      }
      const cameras = (options.views ?? [options.camera ?? this.camera]).map((view) =>
        typeof view === 'string' ? this.viewCamera(view, aspect) : this.captureCamera(view, aspect),
      );
      const shots: Blob[] = [];
      for (const camera of cameras) {
        shots.push(await this.port.capture({ ...base, camera }));
      }
      return await contactSheet(shots, options.columns, format, options.quality);
    } finally {
      if (snapshot) {
        this.styles.restore(snapshot);
        for (const model of this.bodies.keys()) {
          this.restyle(model);
        }
        this.sendStyles();
      }
    }
  }

  /** Applies a detached camera's requested view and fit at the capture aspect, without changing it. */
  private captureCamera(camera: Camera, aspect: number): Camera {
    return camera.clone().attach({
      bounds: (target) => this.bounds(target),
      aspect: () => aspect,
      upAxis: () => this.options.upAxis,
      changed: () => {},
    });
  }

  /** A camera on a named view, fitted to everything shown for a picture of this aspect. */
  private viewCamera(name: ViewName, aspect: number): Camera {
    return this.camera
      .clone()
      .attach({
        bounds: (target) => this.bounds(target),
        aspect: () => aspect,
        upAxis: () => this.options.upAxis,
        changed: () => {},
      })
      .setView(name);
  }

  /** Links camera channels in both directions; all channels are linked by default. */
  link(other: Viewer, options: LinkOptions = {}): () => void {
    return link([this, other], options);
  }

  // Events.

  on(name: ViewerEventName, listener: (event: ViewerEvent) => void): () => void {
    return this.events.on(name, listener);
  }

  addEventListener(name: ViewerEventName, listener: (event: ViewerEvent) => void): void {
    this.events.add(name, listener);
  }

  removeEventListener(name: ViewerEventName, listener: (event: ViewerEvent) => void): void {
    this.events.remove(name, listener);
  }

  // Three.js and drawing.

  /**
   * Takes the home button's next step (DESIGN.md §8.1.3): the home orientation, then the model
   * centred, then the fitted zoom, keeping the rest of the view each time. Returns the step taken,
   * or `null` when the view is already home.
   */
  home(): HomeStep | null {
    this.check();
    return this.navigation.home();
  }

  /** The step the next `home()` takes; the cube's home button names it in its tooltip. */
  get homeStep(): HomeStep {
    return this.navigation.homeStep();
  }

  /**
   * The heights in mm the controls zoom within, as `{ min, max, quantization }`: `minHeight` and
   * `maxHeight`, narrowed so the model covers at least `zoomOutLimit` of the view and is never
   * nearer than float32 precision draws cleanly. `null` when nothing is shown.
   */
  get heightLimits(): { min: number; max: number; quantization: number } | null {
    return this.navigation.heightLimits();
  }

  /** Three.js's objects: unsupported and tied to its version. */
  get three(): Record<string, unknown> {
    const three = this.port.three();
    if (!this.warnedThree) {
      this.warnedThree = true;
      this.events.emit('warning', {
        message: 'viewer.three is unsupported and tied to the Three.js version',
      });
    }
    return three;
  }

  redraw(): void {
    this.port.redraw();
  }

  /** Removes the viewer. Later calls fail with `NotFound`. */
  dispose(): void {
    if (this.disposed) {
      return;
    }
    for (const tour of [...this.tours]) tour.remove();
    unlinkViewer(this);
    this.disposed = true;
    this.endBox(false);
    this.summaryRegion.dispose();
    this.layout?.disconnect();
    globalThis
      .matchMedia?.('(prefers-color-scheme: dark)')
      .removeEventListener('change', this.onScheme);
    this.stop();
    this.navigation.dispose();
    this.stopReferences();
    this.referenceTool.dispose();
    this.stopReferenceUi();
    this.port.dispose();
    endSession(this.session);
  }

  // ModelHost: what the model objects use.

  boundsOf(target: Model | Node | Selection): Box | null {
    return this.bounds(target);
  }

  nodes(model: string): TreeNodeData[] {
    return this.session.models.get(model)?.nodes ?? [];
  }

  part(model: string, name: string): GolfPart | undefined {
    return this.session.host?.model(model)?.forkPart(name);
  }

  definitionName(model: string, part: GolfPart): string {
    const tree = this.session.host?.model(model);
    if (!tree)
      throw new ViewerError(
        'NotFound',
        'No candidate definitions. Pass the definition name as a string.',
      );
    return tree.nameOf(part);
  }

  location(model: string, path: string): GolfLocation | undefined {
    return this.session.host?.model(model)?.partLocation(path);
  }

  async toPage(model: string, name: string): Promise<GolfPart> {
    const bytes = await this.request<Uint8Array>('toStep', { model, name });
    const imported = (await pageGolf(kernelDir(this.options.assets?.kernelBaseUrl))).import_step(
      bytes,
    );
    if (!imported.num_parts()) {
      throw new ViewerError('NotFound', `${name} gave no part`);
    }
    return imported.fork_part(0);
  }

  features(model: string): Feature[] {
    return this.featureLists.get(model) ?? [];
  }

  info(model: string, path: string, ids: string[]): Promise<Record<string, number | string>> {
    return this.request('info', { model, path, ids });
  }

  /**
   * Removes a model from this viewer, and from the kernel when the kernel holds it. A transfer model
   * the kernel never read is only drawn here, so it goes without starting the kernel.
   */
  async removeModel(model: string): Promise<void> {
    this.check();
    const transfer = this.session.transfers.get(model);
    if (!transfer || transfer.read) await this.request('drop', { model });
    this.forget(model);
    this.session.models.delete(model);
    this.events.emit('change', { model: new Model(this, model) });
  }

  /** Sets several styles of one model and restyles it once. */
  applyStyles(
    model: string,
    entries: Array<{ path: string; entity?: string; options: Record<string, unknown> | null }>,
  ): void {
    for (const { path, entity, options } of entries) {
      this.styles.set(
        { model, path, entity },
        options === null ? null : readStyle(options, 'style', this.colorNames),
      );
    }
    if (entries.length) this.restyle(model);
  }

  /**
   * Sends the styles of a model's instances to the drawing layer: of the bodies of the instances
   * at or under `paths`, or of every body. The restyles made in one task are sent together when
   * it ends, each body once, so styling instances one at a time costs as much as styling them
   * together.
   */
  restyle(model: string, duration = 0, paths?: string[]): void {
    this.boundsVersion += 1;
    this.fitWhileUntouched();
    let pending = this.pendingStyles.get(model);
    if (!pending) {
      pending = { bodies: new Set(), durations: new Map() };
      this.pendingStyles.set(model, pending);
      if (this.pendingStyles.size === 1) {
        queueMicrotask(() => this.sendStyles());
      }
    }
    const all = !paths || paths.includes('');
    if (all) {
      pending.bodies = 'all';
    }
    const index = this.instanceIndex(model);
    const instances = all
      ? (index.paths.get('') ?? [])
      : new Set(paths?.flatMap((path) => index.paths.get(path) ?? []));
    for (const n of instances) {
      if (n.part !== undefined) {
        if (pending.bodies !== 'all') {
          pending.bodies.add(n.part);
        }
        pending.durations.set(n.path, duration);
      }
    }
  }

  /**
   * Sends the restyles made since it last ran: when the task that made them ends, or before
   * anything that reads the drawing layer (picking, capture), so it sees them.
   */
  private sendStyles(): void {
    const pending = [...this.pendingStyles];
    this.pendingStyles.clear();
    if (this.disposed) {
      return;
    }
    for (const [model, { bodies, durations }] of pending) {
      this.sendModelStyles(model, bodies, durations);
    }
  }

  private sendModelStyles(
    model: string,
    which: Set<string> | 'all',
    durations: Map<string, number>,
  ): void {
    const bodies = [...this.bodiesOf(model)].filter((b) => which === 'all' || which.has(b));
    for (const body of bodies) {
      const instances = this.instancesOfBody(model, body);
      const rows = instances.map((node): InstanceStyle => {
        const file = this.options.modelColours
          ? this.session.transfers.get(model)?.colours.get(node.name)
          : undefined;
        const pageColor =
          this.partColors.get(`${model}\u0000${node.name}`) ??
          this.partColors.get(`${model}\u0000${body}`);
        const own = pageColor ?? file?.base ?? '';
        const faceColors = new Map(file?.faces);
        if (this.options.modelColours && !file) {
          for (const face of this.session.models.get(model)?.bodies.get(body)?.faces.values() ??
            []) {
            if (face.color) faceColors.set(face.id, face.color);
          }
        }
        const s = this.styles.resolve({ model, path: node.path });
        const selectedFaces = this.measureTool.on
          ? []
          : this.selectedEntities(model, node.path, 'Face');
        const faceIds = new Set([
          ...this.styles
            .entityTargetsAt(model, node.path)
            .filter((t) => t.entity?.startsWith('Face'))
            .map((t) => t.entity as string),
          ...selectedFaces,
          ...faceColors.keys(),
        ]);
        const faces = [...faceIds].map((id) => {
          const e = this.styles.resolve({ model, path: node.path, entity: id });
          return {
            id,
            style: {
              color: selectedFaces.includes(id)
                ? groupHex(this.groupFor({ model, path: node.path, entity: id }) ?? 'orange')
                : e.color || s.color || pageColor || faceColors.get(id) || own,
              opacity: e.opacity,
              visible: e.visible,
              surface: e.surface,
              side: e.side,
            },
          };
        });
        // Edges styled on their own or bounded by selected faces, grouped by colour and width.
        const groups = new Map<string, EdgeGroup>();
        const state = this.session.models.get(model)?.bodies.get(body);
        const faceEdges = new Map<string, GroupColour>();
        for (const item of this.measureTool.on ? [] : this.selected) {
          if (item.model !== model || item.path !== node.path || !item.entity?.startsWith('Face'))
            continue;
          for (const edge of state?.faces.get(item.entity)?.edges ?? []) {
            if (faceEdges.get(edge) !== this.group) faceEdges.set(edge, item.group);
          }
        }
        const free = new Set([
          ...[...(state?.edges.values() ?? [])].filter((edge) => edge.free).map((edge) => edge.id),
          ...(state?.points ?? []).map((point) => point.id),
        ]);
        const selected = new Set([
          ...(this.measureTool.on ? [] : this.selectedEntities(model, node.path, 'Edge')),
          ...(this.measureTool.on ? [] : this.selectedEntities(model, node.path, 'Mark')),
          ...(this.measureTool.on ? [] : this.selectedEntities(model, node.path, 'Vertex')),
        ]);
        const styled = this.styles.entityTargetsAt(model, node.path).flatMap((t) => t.entity ?? []);
        const mixed = state?.faces.size && (s.color || own) ? free : [];
        for (const id of new Set([...styled, ...selected, ...mixed, ...faceEdges.keys()])) {
          if (!id.startsWith('Edge') && !id.startsWith('Mark') && !free.has(id)) continue;
          const e = this.styles.resolve({ model, path: node.path, entity: id });
          const colour = this.measureTool.on
            ? undefined
            : (this.groupFor({ model, path: node.path, entity: id }) ?? faceEdges.get(id));
          const color = colour ? groupHex(colour) : e.color || (free.has(id) && own) || look.edge;
          const width = colour ? look.highlightWidth : e.strokeWidth;
          const key = `${color} ${width}`;
          const group = groups.get(key) ?? { ids: [], color, width };
          group.ids.push(id);
          groups.set(key, group);
        }
        return {
          path: node.path,
          matrix: node.partToWorld ?? node.location ?? IDENTITY,
          bodyToPart: node.bodyToPart,
          pickable: s.pickable,
          face: {
            color: s.color || own,
            opacity: s.opacity,
            visible: s.visible,
            surface: s.surface,
            side: s.side,
          },
          edge: {
            strokeWidth: s.strokeWidth,
            visible: s.visible,
            showThrough: s.showThrough,
            color:
              state?.faces.size === 0
                ? s.color || own || look.edge
                : s.opacity < 1 && this.themeName() === 'dark'
                  ? '#bdc8d8'
                  : look.edge,
          },
          offset: { position: s.position, rotation: s.rotation },
          duration: durations.get(node.path) ?? 0,
          faces,
          edges: [...groups.values()],
          render: {
            blendMode: s.blendMode,
            depthMode: s.depthMode,
            side: s.side,
            computedMaterial: s.computedMaterial,
            outline:
              !this.measureTool.on && this.outlineGroup(model, node.path)
                ? groupHex(this.outlineGroup(model, node.path) as GroupColour)
                : s.outline === 'none'
                  ? null
                  : s.outline,
            outlineDepth: s.outlineDepth,
            thickness: s.thickness,
            thicknessColors: s.computedMaterialColors,
          },
        };
      });
      this.port.setStyles(model, body, rows);
    }
  }

  // The rest is private.

  /** The background: the option, or the theme's when the option is empty. */
  private backgroundColor(): string {
    if (this.options.background) {
      return parseColor(this.options.background, 'background', this.colorNames);
    }
    return this.themeName() === 'dark' ? '#181a20' : '#f2efe9';
  }

  /** The theme in effect: the option, or for `auto` the page's colour scheme, then the system's. */
  themeName(): 'light' | 'dark' {
    if (this.options.theme !== 'auto') {
      return this.options.theme;
    }
    const parent = this.element?.parentElement;
    const scheme =
      parent && 'getComputedStyle' in globalThis ? getComputedStyle(parent).colorScheme : '';
    if (scheme === 'light' || scheme === 'dark') {
      return scheme;
    }
    return globalThis.matchMedia?.('(prefers-color-scheme: dark)').matches === true
      ? 'dark'
      : 'light';
  }

  /** @internal Rejects a disposed viewer before it joins a link group. */
  assertActive(): void {
    this.check();
  }

  private check(): void {
    if (this.disposed) {
      throw new ViewerError('NotFound', 'the viewer was disposed');
    }
  }

  drawnFaces(model: string, part: string): ReadonlyMap<string, Float32Array> {
    const faces = this.session.models.get(model)?.bodies.get(part)?.faces;
    return new Map([...(faces ?? new Map())].map(([id, face]) => [id, face.positions]));
  }

  /** See `ModelOwner.drawnEdgeIds`. */
  drawnEdgeIds(model: string, part: string): string[] {
    return [...(this.session.models.get(model)?.bodies.get(part)?.edges.keys() ?? [])];
  }

  /** See `Model.applyChange`. */
  async applyChange(
    model: string,
    source: string | URL | ArrayBuffer | Uint8Array | Blob,
  ): Promise<void> {
    this.check();
    const entry = this.session.transfers.get(model);
    if (!entry) {
      throw invalid('applyChange', `model ${model} was not loaded from a transfer file`);
    }
    const { bytes } = await readSource(source);
    const file = readTransfer(bytes);
    if (file.kind !== 'change') {
      throw invalid('applyChange', 'the file is a whole model, not a change');
    }
    const next = replayOwned(entry.file, file.change);
    const update = modelEvents(model, next);
    const previous = new Map(
      entry.instances.map((use, i) => [
        use.leaf ?? String(i),
        {
          name: use.name,
          geometry: this.nodes(model)[i]?.part,
          body: entry.file.bodies[use.body],
        },
      ]),
    );
    const renames = new Map<string, string>();
    const geometryNames = new Map<string, string>();
    const retained = new Map<string, TransferModel['bodies'][number]>();
    for (const [i, use] of update.instances.entries()) {
      const old = previous.get(use.leaf ?? String(i));
      if (!old) continue;
      renames.set(old.name, use.name);
      const geometry = update.nodes[i].part;
      if (old.geometry && geometry && !geometryNames.has(old.geometry) && !retained.has(geometry)) {
        geometryNames.set(old.geometry, geometry);
        retained.set(geometry, old.body);
      }
    }
    if (entry.display) {
      for (const style of entry.display.parts) style.name = renames.get(style.name) ?? style.name;
      entry.display.frame = entry.display.frame.map((name) => renames.get(name) ?? name);
    }
    entry.file = next;
    entry.instances = update.instances;
    entry.colours = instanceColours(next, update.instances);
    entry.changes.push(bytes);
    this.session.renameInstances(model, geometryNames, update.nodes);
    const bodyRows = new Map(update.instances.map((use) => [use.name, next.bodies[use.body]]));
    for (const event of update.bodies) {
      const old = retained.get(event.body);
      const current = bodyRows.get(event.body);
      if (old && current) {
        const oldFaces = new Map(old.faces?.map((f) => [idText('Face', f.id), f.mesh]));
        const newFaces = new Map(current.faces?.map((f) => [idText('Face', f.id), f.mesh]));
        const lines = (body: TransferModel['bodies'][number]) =>
          new Map<string, unknown>([
            ...(body.edges ?? []).map((e): [string, unknown] => [idText('Edge', e.id), e.line]),
            ...markLines(body.marks ?? [], body.faces ?? []).map((m): [string, unknown] => [
              m.id,
              m.points,
            ]),
          ]);
        const oldEdges = lines(old);
        const newEdges = lines(current);
        event.whole = false;
        event.faces = event.faces.filter((f) => oldFaces.get(f.id) !== newFaces.get(f.id));
        event.edges = event.edges.filter((e) => oldEdges.get(e.id) !== newEdges.get(e.id));
        event.removedFaces = [...oldFaces.keys()].filter((id) => !newFaces.has(id));
        event.removedEdges = [...oldEdges.keys()].filter((id) => !newEdges.has(id));
        if (
          !event.faces.length &&
          !event.edges.length &&
          !event.removedFaces.length &&
          !event.removedEdges.length &&
          old.closed === current.closed &&
          old.vertices?.length === current.vertices?.length &&
          old.vertices?.every((v, j) => {
            const after = current.vertices?.[j];
            return (
              after &&
              v.point === after.point &&
              idText('Vertex', v.id) === idText('Vertex', after.id)
            );
          })
        )
          continue;
      }
      this.session.accept({ v: 1, kind: 'changes', payload: event });
    }
    if (entry.read) void this.sendTransfer(model).catch(() => undefined);
  }

  /** Sends the file and its changes, in order, to the kernel. */
  private sendTransfer(model: string): Promise<void> {
    const entry = this.session.transfers.get(model);
    if (!entry) return Promise.resolve();
    const { name, bytes } = entry;
    const after = entry.read?.catch(() => undefined) ?? Promise.resolve();
    const read = after.then(async () => {
      await this.session.client.request<LoadResult>('load', {
        model,
        name,
        bytes,
        changes: [...entry.changes],
      });
    });
    entry.read = read;
    // A read that failed is sent again at the next request.
    read.catch(() => {
      if (entry.read === read) entry.read = undefined;
    });
    return read;
  }

  private async request<T>(kind: RequestKind, payload: unknown): Promise<T> {
    this.check();
    // Every transfer file is read before a request, so the request finds its model.
    await Promise.all(
      [...this.session.transfers.keys()].map(
        (m) => this.session.transfers.get(m)?.read ?? this.sendTransfer(m),
      ),
    );
    return this.session.client.request<T>(kind, payload);
  }

  /** A part as STEP bytes, for a kernel in a worker. */
  private async toBytes(part: unknown): Promise<Uint8Array> {
    if (part instanceof Uint8Array) {
      return part;
    }
    const golf = await pageGolf(kernelDir(this.options.assets?.kernelBaseUrl));
    const list = new golf.PartList();
    list.push(part as GolfPart);
    return golf.export_step(list);
  }

  private bodiesOf(model: string): Set<string> {
    let set = this.bodies.get(model);
    if (!set) {
      set = new Set();
      this.bodies.set(model, set);
    }
    return set;
  }

  private instancesOfBody(model: string, body: string): TreeNodeData[] {
    return this.instanceIndex(model).bodies.get(body) ?? [];
  }

  private instanceIndex(model: string) {
    const nodes = this.nodes(model);
    let index = this.instanceIndices.get(nodes);
    if (!index) {
      index = {
        bodies: new Map<string, TreeNodeData[]>(),
        paths: new Map<string, TreeNodeData[]>(),
      };
      for (const node of nodes) {
        if (node.kind !== 'instance' || node.part === undefined) continue;
        const body = index.bodies.get(node.part) ?? [];
        body.push(node);
        index.bodies.set(node.part, body);
        let path = node.path;
        for (;;) {
          const under = index.paths.get(path) ?? [];
          under.push(node);
          index.paths.set(path, under);
          if (path === '') break;
          path = path.slice(0, Math.max(0, path.lastIndexOf('/')));
        }
      }
      this.instanceIndices.set(nodes, index);
    }
    return index;
  }

  private placeAll(model: string): void {
    const used = new Set(this.nodes(model).map((n) => n.part));
    for (const body of [...this.bodiesOf(model)]) {
      if (!used.has(body)) {
        this.port.removeBody(model, body);
        this.bodiesOf(model).delete(body);
      }
    }
  }

  /** What the viewer shows, in sentences, as its hidden summary for screen readers says it. */
  get summary(): string {
    return summarise(this.summaryInput()).join(' ');
  }

  private summaryInput() {
    return {
      models: [...this.showing].map((model) => ({
        name: model,
        parts: this.nodes(model)
          .filter((node) => node.kind === 'instance')
          .map((node) => node.name),
      })),
      sections: this.sectionList.length + (this.viewerPlane ? 1 : 0),
      selected: this.selection.map((s) =>
        s instanceof Selection ? `${s.ids.length} of ${s.instance.name}` : s.name,
      ),
    };
  }

  /** Writes the summary again when the task that changed what it says ends. */
  private refreshSummary(): void {
    if (this.summaryQueued) return;
    this.summaryQueued = true;
    queueMicrotask(() => {
      this.summaryQueued = false;
      if (!this.disposed) this.summaryRegion.write(summarise(this.summaryInput()));
    });
  }

  private refreshParts(): void {
    this.refreshSummary();
    this.port.setPartsList?.(
      this.options.partsList,
      [...this.showing].flatMap((model) =>
        this.nodes(model)
          .filter((node) => node.kind === 'instance')
          .map((node) => ({ model, path: node.path, name: node.name })),
      ),
    );
  }

  private forget(model: string): void {
    for (const body of this.bodiesOf(model)) {
      this.port.removeBody(model, body);
    }
    this.bodies.delete(model);
    this.showing.delete(model);
    this.setSelection(this.selected.filter((item) => item.model !== model));
    this.fitWhileUntouched();
    this.refreshParts();
    this.styles.drop(model);
    this.featureLists.delete(model);
    this.session.transfers.delete(model);
  }

  private onSession(event: SessionEvent): void {
    this.boundsVersion += 1;
    if (event.kind === 'lost') {
      for (const model of event.models) {
        if (this.showing.has(model) && !this.session.models.has(model)) {
          this.forget(model);
        }
      }
      this.events.emit('error', {
        message: 'the kernel stopped; saved transfer models reload at the next request',
      });
      return;
    }
    if (!this.showing.has(event.model)) {
      return;
    }
    if (event.kind === 'tree') {
      if (event.paths) {
        const paths = event.paths;
        this.styles.remapPaths(event.model, paths);
        this.setSelection(
          this.selected.flatMap((item) => {
            if (item.model !== event.model) return [item];
            return paths(item.path).map((path) => ({ ...item, path }));
          }),
        );
      }
      this.pruneSelection(event.model);
      this.placeAll(event.model);
      this.restyle(event.model);
      this.refreshParts();
      this.fitWhileUntouched();
      if (event.existed) {
        this.events.emit('change', { model: new Model(this, event.model) });
      }
      return;
    }
    const { changes, gone } = event;
    this.port.applyChanges(changes);
    this.bodiesOf(event.model).add(changes.body);
    this.dropGoneStyles(event.model, changes.body, gone);
    this.pruneSelection(event.model);
    this.restyle(event.model);
    this.fitWhileUntouched();
  }

  /** Face styles on faces a live edit removed are dropped, each with a warning. */
  private dropGoneStyles(model: string, body: string, gone: string[]): void {
    if (gone.length === 0) {
      return;
    }
    const paths = new Set(this.instancesOfBody(model, body).map((n) => n.path));
    const lost = new Set(gone);
    for (const target of this.styles.entityTargets(model)) {
      if (paths.has(target.path) && target.entity && lost.has(target.entity)) {
        this.styles.set(target, null);
        this.events.emit('warning', {
          message: `${model} ${target.path} ${target.entity}: the face is gone after an edit, so its style was removed`,
        });
      }
    }
  }

  /**
   * Drops from the selection what a change to `model` took away: instances under paths its tree no
   * longer has, and faces and edges their instance no longer draws.
   */
  private pruneSelection(model: string): void {
    const nodes = new Map(this.nodes(model).map((n) => [n.path, n]));
    const kept = this.selected.filter((i) => {
      if (i.model !== model || i.path === '') return true;
      const node = nodes.get(i.path);
      if (!node) return false;
      if (!i.entity || node.part === undefined) return true;
      if (i.entity.startsWith('Face')) return this.drawnFaces(model, node.part).has(i.entity);
      if (i.entity.startsWith('Edge'))
        return this.drawnEdgeIds(model, node.part).includes(i.entity);
      if (i.entity.startsWith('Vertex')) {
        const body = this.session.models.get(model)?.bodies.get(node.part);
        const id = i.entity;
        return Boolean(
          body?.points?.some((point) => point.id === id) ||
            (body && [...body.edges.values()].some((edge) => edge.vertices.includes(id))),
        );
      }
      return true;
    });
    if (kept.length !== this.selected.length) this.setSelection(kept);
  }

  /** True while an automatic fit is being sent to linked viewers. */
  get isAutomaticFit(): boolean {
    return this.automaticFit;
  }

  /** Apply a linked camera without treating another viewer's automatic fit as an explicit move. */
  receiveLinkedCamera(apply: () => void, automatic: boolean): void {
    const previous = this.automaticFit;
    if (automatic) this.automaticFit = true;
    try {
      apply();
    } finally {
      this.automaticFit = previous;
    }
  }

  private fitWhileUntouched(): void {
    if (this.cameraMoved) return;
    const box = this.bounds();
    const rect = this.port.rect();
    if (!box || rect.width <= 0 || rect.height <= 0) return;
    const aspect = rect.width / rect.height;
    const kept = this.fitBox;
    if (
      this.fitAspect === aspect &&
      kept &&
      [0, 1, 2].every((i) => kept.min[i] === box.min[i] && kept.max[i] === box.max[i])
    )
      return;
    this.fitBox = box;
    this.fitAspect = aspect;
    this.automaticFit = true;
    try {
      this.camera.fit();
    } finally {
      this.automaticFit = false;
    }
  }

  /** What the view cube asks of the viewer. */
  private cubeActions(): CubeActions {
    return {
      move: (view, kind) => this.navigation.moveTo(view, kind),
      home: () => {
        this.home();
      },
      homeStep: () => this.homeStep,
    };
  }

  /** The bounds of a fit target, or of everything shown, with instances placed and moved by their styles. */
  private bounds(target?: FitTarget): Box | null {
    if (target) return this.measureBounds(target);
    // The box of everything shown is asked for on every frame of a spin, for its pivot: it is kept
    // until a style, the kernel's models or the models shown change.
    const key = `${this.boundsVersion}|${[...this.showing].join('\u0000')}`;
    if (this.boundsKept?.key !== key) this.boundsKept = { key, box: this.measureBounds() };
    const box = this.boundsKept.box;
    return box && { min: [...box.min], max: [...box.max] };
  }

  /** The bounds of a fit target, or of everything shown, measured now. */
  private measureBounds(target?: FitTarget): Box | null {
    const min = [Infinity, Infinity, Infinity];
    const max = [-Infinity, -Infinity, -Infinity];
    const wanted = target as unknown;
    const only =
      wanted instanceof Model
        ? wanted.name
        : wanted instanceof Node
          ? wanted.model.name
          : wanted instanceof Selection
            ? wanted.instance.model.name
            : null;
    for (const model of this.showing) {
      if (only !== null && only !== model) {
        continue;
      }
      for (const node of this.nodes(model)) {
        if (node.kind !== 'instance' || !node.part) {
          continue;
        }
        if (wanted instanceof Node || wanted instanceof Selection) {
          // The instance of a selection, or every instance at or under a node: `/0/1` is not under
          // `/0/10`.
          const at = wanted instanceof Selection ? wanted.instance.path : wanted.path;
          const under = (path: string, top: string) => path === top || path.startsWith(`${top}/`);
          if (!(under(at, node.path) || (wanted instanceof Node && under(node.path, at)))) {
            continue;
          }
        }
        const body = this.session.models.get(model)?.bodies.get(node.part);
        if (!body || !Number.isFinite(body.bounds.min[0])) {
          continue;
        }
        const { position, rotation, visible } = this.styles.resolve({ model, path: node.path });
        // The box of everything shown, and of a whole model, holds what is drawn: a hidden model,
        // such as another version kept loaded, does not move the camera's fit or the spin's pivot.
        // A node or a selection keeps its box while hidden, for pages that frame a part first.
        if (!visible && !(wanted instanceof Node || wanted instanceof Selection)) {
          continue;
        }
        const m = moved(
          node.partToWorld ?? node.location ?? IDENTITY,
          position,
          rotation,
          node.bodyToPart,
        );
        for (let c = 0; c < 8; c += 1) {
          const p = [0, 1, 2].map((k) => ((c >> k) & 1 ? body.bounds.max[k] : body.bounds.min[k]));
          for (let k = 0; k < 3; k += 1) {
            const v = m[k] * p[0] + m[4 + k] * p[1] + m[8 + k] * p[2] + m[12 + k];
            min[k] = Math.min(min[k], v);
            max[k] = Math.max(max[k], v);
          }
        }
      }
    }
    return Number.isFinite(min[0])
      ? { min: min as [number, number, number], max: max as [number, number, number] }
      : null;
  }

  /**
   * A left drag in a scheme whose left button does not move the camera draws a box, and its
   * release selects faces according to the box modes (with Shift, adds them). A press that moves
   * less than a click's 4 pixels stays a click.
   */
  private boxInput(input: PortInput): void {
    const box = this.boxDrag;
    if (input.type === 'pointerdown') {
      if (box) this.endBox(false);
      if (
        this.options.selectOnClick &&
        input.device !== 'touch' &&
        input.button === 0 &&
        schemeAction(this.options.scheme, 1, input) === null
      ) {
        this.boxDrag = {
          id: input.id,
          start: [input.x, input.y],
          end: [input.x, input.y],
          add: input.shiftKey,
          active: false,
          modifiers: { ctrlKey: input.ctrlKey, altKey: input.altKey, metaKey: input.metaKey },
        };
      }
      return;
    }
    if (!box) return;
    if (input.type === 'keydown' || input.type === 'keyup') {
      if (input.type === 'keydown' && input.key === 'Escape') {
        this.endBox(false);
        return;
      }
      if (input.key === SELECTION_KEYS.add) {
        box.add = input.type === 'keydown';
        if (box.active) this.previewBox();
      } else if (['Control', SELECTION_KEYS.xray, 'Meta'].includes(input.key)) {
        const key =
          input.key === 'Control'
            ? 'ctrlKey'
            : input.key === SELECTION_KEYS.xray
              ? 'altKey'
              : 'metaKey';
        box.modifiers[key] = input.type === 'keydown';
        if (box.active) this.previewBox();
      }
      return;
    }
    if (
      input.type !== 'pointermove' &&
      input.type !== 'pointerup' &&
      input.type !== 'pointercancel'
    )
      return;
    if (input.id !== box.id) return;
    box.modifiers = { ctrlKey: input.ctrlKey, altKey: input.altKey, metaKey: input.metaKey };
    box.add = input.shiftKey;
    if (input.type === 'pointercancel') {
      this.endBox(false);
      return;
    }
    box.end = [input.x, input.y];
    if (!box.active && Math.hypot(input.x - box.start[0], input.y - box.start[1]) >= 4) {
      box.active = true;
    }
    if (input.type === 'pointerup') {
      this.endBox(box.active);
    } else if (box.active) {
      this.port.setSelectionBox(this.screenBox(box));
      this.previewBox();
    }
  }

  /** Reads the faces once per frame, using the latest box and group. */
  private previewBox(): void {
    if (this.boxFrame) return;
    this.boxFrame = true;
    this.port.animate(() => {
      this.boxFrame = false;
      const box = this.boxDrag;
      if (!box?.active || this.disposed || this.referenceTool.on || this.measureTool.on)
        return false;
      this.sendStyles();
      const state = cameraState(this.camera);
      const screen = this.screenBox(box);
      const faces = this.boxFaces(state, screen, box);
      this.port.setBoxPreview(
        box.add
          ? faces.filter(
              (face) =>
                !this.selected.some(
                  (item) =>
                    item.group === this.group &&
                    sameItem(item, { model: face.model, path: face.instance, entity: face.id }),
                ),
            )
          : faces,
        groupHex(this.group),
      );
      return false;
    });
  }

  private boxFaces(
    state: ReturnType<typeof cameraState>,
    screen: ScreenBox,
    box: NonNullable<Viewer['boxDrag']>,
  ): BoxFace[] {
    const { inclusive, xray } = boxModes(box.modifiers, this.options);
    const candidates = inclusive
      ? this.port.facesTouchingBox(state, screen)
      : this.port.facesInBox(state, screen);
    return xray ? candidates : this.port.visibleFaces(state, screen, candidates);
  }

  private screenBox(box: { start: [number, number]; end: [number, number] }) {
    return {
      left: Math.min(box.start[0], box.end[0]),
      top: Math.min(box.start[1], box.end[1]),
      right: Math.max(box.start[0], box.end[0]),
      bottom: Math.max(box.start[1], box.end[1]),
    };
  }

  /** Ends the selection box, selecting the faces inside it when `select` is true. */
  private endBox(select: boolean): void {
    const box = this.boxDrag;
    this.boxDrag = null;
    if (!box?.active) return;
    this.port.setSelectionBox(null);
    this.port.setBoxPreview(null, groupHex(this.group));
    if (!select || this.referenceTool.on || this.measureTool.on) return;
    this.sendStyles();
    const state = cameraState(this.camera);
    const screen = this.screenBox(box);
    const faces = this.boxFaces(state, screen, box);
    const items = faces.map(
      (face): SelectionItem => ({
        model: face.model,
        path: face.instance,
        entity: face.id,
        group: this.group,
      }),
    );
    this.addToGroup(items, box.add);
  }

  private onInput(input: PortInput): void {
    if (this.disposed) {
      return;
    }
    if (input.type === 'pointerdown') this.pressed.add(input.button);
    if (input.type === 'pointerup' || input.type === 'pointercancel')
      this.pressed.delete(input.button);
    if (input.type === 'blur') {
      this.pressed.clear();
      this.endBox(false);
    }
    if (input.type === 'pointerleave') {
      this.referenceTool.input(input);
      this.hoverPosition = null;
      this.showHover(null);
      return;
    }
    if (input.type === 'pointerdown' || input.type === 'pointercancel' || input.type === 'blur') {
      this.hoverPosition = null;
      this.showHover(null);
    }
    if (this.options.controls && input.type !== 'click') {
      this.navigation.input(input);
    }
    if (!this.referenceTool.on && !this.measureTool.on) this.boxInput(input);
    else if (this.boxDrag) this.endBox(false);
    if (
      input.type === 'click' &&
      !this.measureTool.on &&
      (this.referenceTool.on || this.options.selectOnClick)
    ) {
      const name = this.port.pickReference(cameraState(this.camera), input.clientX, input.clientY);
      if (name) {
        this.activeReference = name;
        this.showReferenceGizmo();
        return;
      }
      this.activeReference = null;
      this.showReferenceGizmo();
    }
    if (input.type === 'keydown' && input.key === 'Escape') {
      this.activeReference = null;
      this.showReferenceGizmo();
    }
    if (this.measureTool.on) return;
    if (this.referenceTool.input(input)) {
      if (this.referenceTool.on) this.showHover(null);
      return;
    }
    if (input.type === 'click') {
      const hits = this.pickAt(input);
      this.events.emit('pick', { hits });
      if (this.options.selectOnClick) {
        // The nearest face: an edge or vertex near the cursor does not stop a click on its face.
        const hit = hits.find((h) => h.kind === 'face');
        const item = hit && { model: hit.model, path: hit.instance, entity: hit.id };
        if (!input.shiftKey) this.addToGroup(item ? [item] : [], false);
        else if (item && this.selected.some((i) => i.group === this.group && sameItem(i, item))) {
          this.setSelection(
            this.selected.filter((i) => i.group !== this.group || !sameItem(i, item)),
          );
        } else if (item) this.addToGroup([item], true);
      }
    } else if (
      input.type === 'keydown' &&
      input.key === 'Escape' &&
      this.options.selectOnClick &&
      this.selected.length > 0
    ) {
      this.clearSelection();
    } else if (input.type === 'pointermove') {
      this.hoverMove(input);
    }
  }
}

/** Held modifiers invert the corresponding box toggle; Meta acts as Ctrl on macOS. */
function boxModes(
  modifiers: { ctrlKey: boolean; altKey: boolean; metaKey: boolean },
  toggles: Pick<ViewerOptions, 'inclusiveSelect' | 'xraySelect'>,
): { inclusive: boolean; xray: boolean } {
  return {
    inclusive: toggles.inclusiveSelect !== (modifiers.ctrlKey || modifiers.metaKey),
    xray: toggles.xraySelect !== modifiers.altKey,
  };
}

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

/**
 * One selected thing: a model (path `''`), an instance or node by path, or a face, edge or vertex
 * of an instance.
 */
type SelectionItem = { model: string; path: string; entity?: string; group: GroupColour };

/**
 * What `select` takes: a model, node or instance, a selection of an instance's entities, or a hit.
 */
export type Selectable =
  | Model
  | Node
  | Instance
  | Selection
  | { model: string; instance: string; kind: 'face' | 'edge' | 'vertex' | 'mark'; id: string };

const sameItem = (
  a: Pick<SelectionItem, 'model' | 'path' | 'entity'>,
  b: Pick<SelectionItem, 'model' | 'path' | 'entity'>,
) => a.model === b.model && a.path === b.path && a.entity === b.entity;

/** The items of a selectable thing. */
function selectionItems(t: Selectable): Array<Omit<SelectionItem, 'group'>> {
  if (t instanceof Selection) {
    return t.ids.map((entity) => ({
      model: t.instance.model.name,
      path: t.instance.path,
      entity,
    }));
  }
  if (t instanceof Model) return [{ model: t.name, path: '' }];
  if (t instanceof Node) return [{ model: t.model.name, path: t.path }];
  if (t && typeof t === 'object' && 'instance' in t && 'id' in t) {
    return [{ model: t.model, path: t.instance, entity: t.id }];
  }
  throw invalid('select', 'takes models, nodes, instances, selections or hits');
}

/** The kernel's reference to an instance or a selection. */
function refOf(x: Instance | Selection): { model: string; path: string; ids: string[] } {
  if (x instanceof Selection) {
    return { model: x.instance.model.name, path: x.instance.path, ids: x.ids };
  }
  if (x instanceof Instance) {
    return { model: x.model.name, path: x.path, ids: [] };
  }
  throw invalid('inspect', 'needs an instance or a selection');
}

// Each option is a property of the viewer.
for (const key of Object.keys(defaultOptions) as Array<keyof ViewerOptions>) {
  Object.defineProperty(Viewer.prototype, key, {
    get(this: Viewer) {
      return this.settings[key];
    },
    set(this: Viewer, value: unknown) {
      this.set({ [key]: value } as Partial<ViewerOptions>);
    },
    configurable: true,
  });
}

// `viewer.shown`: the model of the page's own parts.
Object.defineProperty(Viewer.prototype, 'shown', {
  get(this: Viewer) {
    return this.shownModel;
  },
});

/** What `viewer.capture` takes. */
export type CaptureOptions = {
  /** The view; the viewer's own camera by default. */
  camera?: Camera;
  /** Size in CSS pixels; the viewer's by default. */
  width?: number;
  height?: number;
  /** Device pixels for each CSS pixel; 1 by default. */
  dpr?: number;
  /** The background colour; the viewer's by default. */
  background?: string;
  /** A transparent background. */
  alpha?: boolean;
  /** `png` (the default) or `webp`. */
  format?: 'png' | 'webp';
  /** WebP quality, 0 to 1. */
  quality?: number;
  /** Several views in one picture, in a grid: cameras or view names. */
  views?: Array<Camera | ViewName>;
  /** The grid's columns; about the square root of the number of views by default. */
  columns?: number;
  /** Styles for this picture only, put back afterwards: an instance, node, model or selection each. */
  style?: Array<{
    target: { style(options?: Record<string, unknown> | null): unknown };
    style: Record<string, unknown>;
  }>;
};

/** Lays pictures of one size out in a grid, left to right, then down, as one image. */
async function contactSheet(
  shots: Blob[],
  columns: number | undefined,
  format: 'png' | 'webp',
  quality: number | undefined,
): Promise<Blob> {
  const images = await Promise.all(shots.map((s) => createImageBitmap(s)));
  const across = Math.min(images.length, columns ?? Math.ceil(Math.sqrt(images.length)));
  const down = Math.ceil(images.length / across);
  const { width, height } = images[0];
  const canvas = new OffscreenCanvas(width * across, height * down);
  const context = canvas.getContext('2d');
  if (!context) {
    throw new Error('no 2D canvas for the capture');
  }
  images.forEach((image, i) => {
    context.drawImage(image, (i % across) * width, Math.floor(i / across) * height);
    image.close();
  });
  return canvas.convertToBlob({ type: `image/${format}`, quality });
}
