// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the viewer needs from the drawing layer. The browser's is `render/port.ts`; the Node tests
// use `fake-renderer.ts`.

import type { InputBinding } from '../core/binding-types.ts';
import type { Camera, CameraState } from '../core/camera.ts';
import type { HomeStep } from '../core/home.ts';
import type { InputEvent, PointerInput } from '../core/input.ts';
import type { Shape } from '../core/shapes.ts';
import type { SurfaceGridLook } from '../core/surface-grid.ts';
import type { Vec3 } from '../core/vec3.ts';
import type { BodyChanges } from '../kernel/mesh.ts';
import type { BoxFace, Hit, PickInstance, ScreenBox } from '../render/pick.ts';
import type { ScanItem } from '../render/scene.ts';
import type { SectionDraw, SectionUpdate } from '../render/sections.ts';
import type { FaceStyle } from '../render/style-texture.ts';
import type { HandleClaim } from '../render/transform-input.ts';
import type { RenderStyle } from '../render/variants.ts';
import type { Hint, HintOptions } from '../ui/controls-hint.ts';
import type { DisplayRow } from './display-layer.ts';
import type { GroupColour } from './groups.ts';
import type { ReferenceStore } from './reference-store.ts';
import type { ReferenceTool } from './reference-tool.ts';
import type { SectionUi } from './section-ui.ts';

export type FramePicker = {
  cast(x: number, y: number, radius: number, through: boolean): Hit[];
  path(hit: Hit): Path2D;
};

export type EdgeDisplay = 'visible' | 'hidden' | 'wireframe';

export type { Hit } from '../render/pick.ts';
export type { SectionDraw } from '../render/sections.ts';

export type InputResult = { consumed: boolean };
export type InputHandler = (input: PortInput) => InputResult;

/** The text a scan shows over the view, its colour and the CSS colour of the halo round it. */
export type ScanLabel = { text: string; color: string; halo: string };

/** The controls the drawing layer draws itself: the ruler and the ground grid. */
export type ViewerControls = {
  ruler: boolean;
  rulerUnit: 'mm' | 'cm' | 'm' | 'in';
  grid: boolean;
  upAxis: 'z' | 'y';
  selectOnClick: boolean;
  controls: boolean;
  groupDots: boolean;
  cursor: boolean;
  bindings?: readonly InputBinding[];
};

/** An instance's edge style. */
export type EdgeStyle = {
  strokeWidth?: number;
  opacity?: number;
  color?: string;
  visible?: boolean;
  showThrough?: boolean;
};

/** The resolved appearance of a face's contour and CAD boundaries. */
export type CurveStyle = {
  color: string;
  width: number;
  shape: 'line' | 'tube';
  radius?: number;
};

/** Real CAD edges drawn in their own style; tubes use model millimetres, lines CSS pixels. */
export type EdgeGroup = {
  ids: string[];
  color: string;
  width: number;
  shape?: 'line' | 'tube';
  radius?: number;
  opacity?: number;
};

/** A move from where the model places an instance. */
export type Offset = { position: [number, number, number]; rotation: [number, number, number] };

/**
 * One instance of a body with its styles resolved: the style table's result for the instance and
 * for each of its faces that has a style of its own.
 */
export type InstanceStyle = PickInstance & {
  face: FaceStyle;
  edge: EdgeStyle;
  offset: Offset;
  /** The ms a change of `offset` is animated over; 0 moves it at once. */
  duration: number;
  /** The faces with a style of their own, by face id. */
  faces: Array<{ id: string; style: FaceStyle }>;
  /** Contours belong to host faces, never synthetic CAD edge IDs. */
  contours: Array<{ id: string; style: CurveStyle }>;
  /** All face contours available when the whole view switches to wireframe. */
  wireframeContours?: Array<{ id: string; style: CurveStyle }>;
  /** The edges with a colour or width of their own, a group for each colour and width. */
  edges: EdgeGroup[];
  /** How the surface is drawn: blend mode, depth mode, sides, computed look. */
  render: RenderStyle;
  /** Face selection takes priority over a temporary display layer's outline. */
  selectedOutline?: boolean;
};

/**
 * What the view cube asks of the viewer: moves to a view, animated as `motionSmoothing` says (a
 * roll more quickly), and the home button's steps (`viewer.home()`).
 */
export type CubeActions = {
  move(view: CameraState, kind: 'view' | 'roll'): void;
  roll(degrees: number): void;
  home(): void;
  homeStep(): HomeStep;
};

/** Input from the canvas: the controls' input, and clicks, which pick. */
export type PortInput =
  | InputEvent
  | { type: 'pointerleave' }
  | {
      type: 'click';
      x: number;
      y: number;
      clientX: number;
      clientY: number;
      id: number;
      device: 'mouse' | 'pen' | 'touch';
      button: number;
      buttons: number;
      /** Whether Shift was held: a click then adds to the selection or takes from it. */
      shiftKey: boolean;
      ctrlKey: boolean;
      altKey: boolean;
      metaKey: boolean;
    };

export type ExplorationView = {
  camera: { view: number[]; projectionMatrix: number[] };
  rect: number[];
  query?: number[];
  radius?: number;
  centre?: number[];
};
export interface RenderPort {
  currentPose?(): CapturedCamera;
  setExploration?(
    views: ExplorationView[],
    selected: {
      model: string;
      path: string;
      record: string;
      color: string;
      point: [number, number, number];
    }[],
  ): void;
  applyChanges(changes: BodyChanges): void;
  /**
   * Places a body's instances and styles them, in the order the tree gives them; each row's
   * `duration` animates its offset.
   */
  setStyles(model: string, body: string, instances: InstanceStyle[]): void;
  /** Replaces or clears a named temporary appearance without changing authored styles. */
  setDisplayLayer(name: string, rows: readonly DisplayRow[] | null, capture: boolean): void;
  /** Forgets temporary rows before a model name may be reused. */
  dropDisplayLayerRows(model: string): void;
  removeBody(model: string, body: string): void;
  /** Whether every body's edges behind surfaces are drawn too, fainter. */
  setHiddenEdges?(on: boolean): void;
  /** Sets the whole view's edge display without changing authored part styles. */
  setEdgeDisplay?(mode: EdgeDisplay): void;
  onEdgeDisplayRequest?(handler: (mode: EdgeDisplay) => void): void;
  setCamera(state: CameraState): void;
  /**
   * The colour behind the models; with `transparent`, the canvas is clear there instead, and `color`
   * is what surfaces that fade to the background fade to.
   */
  setBackground(color: string, transparent?: boolean): void;
  /** Draws every body in the surface grid look, or with standard surfaces for `null`. */
  setSurfaceGrid?(look: SurfaceGridLook | null): void;
  /** Retained for older renderer ports; reference-style section gizmos use their own hover colour. */
  setSectionHandleHover?(color: string): void;
  /** Shows or hides the ruler, in its unit, and the ground grid, on the plane across `upAxis`. */
  setViewerControls?(options: ViewerControls): void;
  /** Connects the reference toolbar and group UI to the viewer's state. */
  setReferenceUi?(state: {
    tool: ReferenceTool;
    references: ReferenceStore;
    group(): GroupColour;
    choose(colour: GroupColour): void;
    hasSelection(): boolean;
  }): void;
  refreshReferenceUi?(): void;
  setSectionUi?(host: SectionUi): void;
  refreshSectionUi?(open?: boolean): void;
  cancelSection?(): boolean;
  addHint?(options: HintOptions): Hint;
  /** Shows or hides the view cube, which turns `camera` through `actions`. */
  setViewCube(on: boolean, camera: Camera, actions: CubeActions): void;
  /** Shows or hides the measure tool on the view cube's arc. */
  setMeasure(on: boolean): void;
  /** Turns inspection on or off without changing the shared selection. */
  setMeasureActive?(on: boolean): void;
  onMeasureActive?(handler: (on: boolean) => void): void;
  onToolRequest?(handler: (tool: 'measure' | 'reference', on: boolean) => void): void;
  isMeasureActive?(): boolean;
  setMeasureSelection?(
    entities: readonly import('../ui/measurement-data.ts').MeasuredEntity[],
    force?: boolean,
  ): void;
  onMeasureClear?(handler: () => void): void;
  cancelMeasure?(): boolean;
  /** Shows the viewer's assembly tree without owning its state. */
  setAssemblyTree?(
    on: boolean,
    tree: import('./assembly-tree.ts').AssemblyTree,
    preview: (target: import('./assembly-tree.ts').TreeTarget | null) => void,
  ): void;
  refreshAssemblyTree?(): void;
  /** Marks the tree row of the hovered surface without rebuilding the rows. */
  setTreeHover?(target: import('./assembly-tree.ts').TreeTarget | null): void;
  /** Cuts the view at a plane `[nx, ny, nz, d]`, keeping where `n·p >= d`; `null` shows it whole. */
  setSection(plane: readonly number[] | null): void;
  /**
   * Cuts the models at these sections, each with its own plane, models, cap and drawn plane,
   * replacing those set before. A drawing layer without it takes `setSection` alone.
   */
  setSections?(sections: readonly SectionDraw[], update?: SectionUpdate): void;
  sectionPivot?(index: number): number[] | undefined;
  onSectionPress?(handler: (index: number) => void): void;
  /** Receives the moves of section drag handles: the section's index in `setSections`, its plane. */
  onSectionMove?(
    handler: (
      index: number,
      plane: number[],
      final?: boolean,
      pivot?: readonly number[],
      key?: object,
    ) => void,
  ): void;
  /** Whether a reference handle is hovered or being dragged. */
  referenceGizmoBusy?(): boolean;
  /** Called when a reference handle's hover or drag state changes. */
  onReferenceGizmoBusyChange?(handler: () => void): void;
  setReferenceGizmos?(
    gizmos: ReadonlyArray<{ name: string; kind: 'axis' | 'plane'; origin: Vec3; normal: Vec3 }>,
  ): void;
  setReferenceCandidates?(
    gizmos: ReadonlyArray<{ name: string; kind: 'axis' | 'plane'; origin: Vec3; normal: Vec3 }>,
  ): void;
  onReferenceMove?(
    handler: (name: string, origin: Vec3, normal: Vec3, mode?: 'rotate' | 'translate') => void,
  ): void;
  /** Preview the datum drawing without notifying reference-store subscribers. */
  onReferencePreview?(
    handler: (name: string, origin: Vec3, normal: Vec3) => void,
    clear: () => void,
  ): void;
  pickReference(state: CameraState, clientX: number, clientY: number): string | null;
  /** Hears when the drawing context is lost (`true`) and when it is back and drawn again. */
  onContext?(handler: (lost: boolean) => void): void;
  /** Reports completion or failure of a canvas frame. */
  onDraw?(handler: (error: unknown | null) => void): void;
  /** Replaces one named group of shapes; null removes it. */
  setOverlay(name: string, shapes: readonly Shape[] | null): void;
  /** The colours of the controls drawn over the canvas. */
  setTheme(theme: 'light' | 'dark'): void;
  /** Receives a theme the controls ask for, such as the view cube's dark mode button. */
  onThemeRequest(handler: (theme: 'light' | 'dark') => void): void;
  /** How the measurement tool asks the kernel for golf's inspection report of selected faces. */
  setInspector(
    inspect: (
      entities: import('../ui/measurement-data.ts').MeasuredEntity[],
      options: { maximum?: boolean },
    ) => Promise<unknown>,
  ): void;
  /** Draws Cinema's orbit rings about a point, or removes them (`null`). */
  setOrbitRings(point: [number, number, number] | null): void;
  /** The canvas's size and place on the page, in CSS pixels. */
  rect(): { left: number; top: number; width: number; height: number };
  /** Every hit under the pointer, nearest first; a section cap hides what is behind it. */
  frameState?(): { epoch: number; dpr: number };
  framePicker?(state: CameraState, width: number, height: number): FramePicker;
  pickAt(state: CameraState, clientX: number, clientY: number): Hit[];
  /** The instance whose section cap is the nearest thing under the pointer, if any. */
  capAt?(
    state: CameraState,
    clientX: number,
    clientY: number,
  ): { model: string; path: string; section: number; point: Vec3; normal: Vec3 } | null;
  /**
   * Draws the selected faces and section caps as the hover draws them, in their colours. `section`
   * counts the sections as `setSections` takes them.
   */
  setSelectionLook?(
    faces: ReadonlyArray<{ model: string; path: string; faceId: string; color: string }>,
    caps: ReadonlyArray<{ model: string; path: string; section: number; color: string }>,
  ): void;
  /** Highlights one section cap of an instance in `color`, or none (`null`). */
  setHoverCap?(cap: { model: string; path: string; section: number } | null, color: string): void;
  /** The nearest face or cap; a cap has no CAD face ID (`id` is empty). */
  pickSurface(
    state: CameraState,
    clientX: number,
    clientY: number,
  ): { model: string; instance: string; id: string; point: Vec3; normal: Vec3 } | null;
  snapAt(
    state: CameraState,
    clientX: number,
    clientY: number,
    radius: number,
  ): { point: Vec3; kind: 'vertex' | 'edge'; id: string; model: string; instance: string } | null;
  pickRay(origin: [number, number, number], direction: [number, number, number]): Hit[];
  /** The faces fully inside a box on the canvas, hidden ones included, as `facesInBox` finds. */
  facesInBox(state: CameraState, box: ScreenBox): BoxFace[];
  /** Drawn faces whose projected triangles touch a box, including occluded faces. */
  facesTouchingBox(state: CameraState, box: ScreenBox): BoxFace[];
  /** The faces in `faces` with at least one visible pixel in `box`. */
  visibleFaces(state: CameraState, box: ScreenBox, faces: readonly BoxFace[]): BoxFace[];
  /** Draws the face under the pointer in the named hover overlay, or removes it. */
  setHover(
    face: { model: string; path: string; faceId: string } | null,
    color: string,
    style?: CurveStyle,
  ): void;
  /** Draws the edges of faces a box drag will select, or removes them (`null`). */
  setBoxPreview(
    faces: readonly BoxFace[] | null,
    color: string,
    styles?: readonly CurveStyle[],
  ): void;
  /** Draws the box a selection drag spans, or removes it (`null`). */
  setSelectionBox(box: ScreenBox | null): void;
  capture(options: {
    camera?: Camera;
    width?: number;
    height?: number;
    dpr?: number;
    background?: string;
    /** A transparent background; a drawing layer that cannot draw one ignores it. */
    alpha?: boolean;
  }): Promise<Blob>;
  /**
   * Draws a picture as `capture` does, and gives the camera it was drawn with. A drawing layer
   * without it cannot say where its pictures look.
   */
  captureFrame?(options: Parameters<RenderPort['capture']>[0]): Promise<CapturedFrame>;
  three(): Record<string, unknown>;
  onInput(handler: InputHandler): void;
  /** Probe visible controls at press, then send only the owning pointer to that control. */
  probeHandle?(at: readonly [number, number]): readonly HandleClaim[];
  beginHandle?(claim: HandleClaim, input: PointerInput): void;
  updateHandle?(input: PointerInput): void;
  endHandle?(input: PointerInput, cancel: boolean): void;
  cancelHandle?(): boolean;
  /** Called when the port cancels a handle because its visible owner changed. */
  onHandleCancelled?(handler: () => void): void;
  /**
   * Plays the scan `viewer.scan` asks for over these instances: `startScan` once, `moveScan` each
   * frame with the line's place as a share of the view's width, `endScan` when it has passed. A
   * drawing layer without them draws no scan. `label`, when given, shows at the top centre of the
   * view until `endScan`, in its colour with a halo round the letters.
   */
  startScan?(
    kind: 'capture' | 'inspect',
    items: readonly ScanItem[],
    edgeColor: string,
    label: ScanLabel | null,
  ): void;
  moveScan?(position: number): void;
  endScan?(): void;
  /**
   * Shows a scan's `label` alone, with no line and no band, as `viewer.scan` does under reduced
   * motion; `null` removes it.
   */
  showScanLabel?(kind: 'capture' | 'inspect', label: ScanLabel | null): void;
  /**
   * Shows `label` at the top centre of the view, where a scan's label shows, until the next call;
   * `null` removes it. A scan's label shows in its place while the scan plays.
   */
  showStatusLabel?(label: ScanLabel | null): void;
  /** Runs `step` each frame until it returns false. */
  animate(step: (now: number) => boolean): void;
  redraw(): void;
  dispose(): void;
}

/** The camera a picture was drawn with: three.js's matrices as 16 numbers, column-major. */
export type CapturedCamera = {
  projection: 'orthographic' | 'perspective';
  /** World millimetres to camera space (`matrixWorldInverse`). */
  view: number[];
  /** Camera space to clip space (`projectionMatrix`), with the depth range fitted. */
  projectionMatrix: number[];
  /** The depth range, in millimetres from the camera. */
  near: number;
  far: number;
};

/** A picture and the camera it was drawn with. */
export type CapturedFrame = {
  png: Blob;
  camera: CapturedCamera;
  /** The picture's size in device pixels. */
  width: number;
  height: number;
};
