// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The three.js scene (DESIGN.md §7.4): one geometry per body, drawn once per instance; a body with
// two or more instances is one InstancedMesh. Each body has its edges, drawn by one mesh per
// instance, and a style texture. Drawing happens on demand, at most once a frame.

import {
  BackSide,
  Box3,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  Euler,
  Float32BufferAttribute,
  FrontSide,
  HemisphereLight,
  type InstancedBufferGeometry,
  InstancedMesh,
  type Material,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  type MeshStandardMaterial,
  type Object3D,
  OrthographicCamera,
  PerspectiveCamera,
  type ShaderMaterial,
  Scene as ThreeScene,
  Vector2,
  Vector3,
  WebGLRenderer,
  type WebGLRenderTarget,
} from 'three';
import type { CameraState } from '../core/camera.ts';
import { look } from '../core/look.ts';
import { depthRange as perspectiveDepthRange } from '../core/projection.ts';
import type { Box } from '../core/views.ts';
import type { BodyChanges } from '../kernel/mesh.ts';
import { type ApplyResult, BodyBuffers } from './body-buffers.ts';
import { depthRange, type PlacedBox } from './depth-range.ts';
import { EDGE_COLOR, EdgeLayer, edgeDepthOffset } from './edges.ts';
import type { IdDraw } from './face-ids.ts';
import { Grid } from './grid.ts';
import { type OutlineDraw, type OutlineGroups, Outlines } from './outlines.ts';
import { SectionHandles } from './section-handles.ts';
import { type SectionBody, type SectionDraw, Sections } from './sections.ts';
import { type FaceStyle, StyleTexture } from './style-texture.ts';
import { setThickness, thicknessRange } from './thickness.ts';
import {
  DEFAULT_RENDER,
  DEPTH_CLEAR_ORDER,
  disposeSurface,
  type RenderStyle,
  renderKey,
  renderOrder,
  seeThroughOf,
  solidOf,
  surfaceMaterial,
  type ThicknessLook,
} from './variants.ts';

/** The colour of a part that has none of its own. */
export const DEFAULT_PART_COLOR = '#a3b9c8';

type EdgeMesh = Mesh<InstancedBufferGeometry, ShaderMaterial>;

/** A move from where the model places an instance: a position in mm and turns in degrees. */
export type Offset = { position: [number, number, number]; rotation: [number, number, number] };

/** How an instance's edges are drawn. */
export type EdgeStyle = {
  strokeWidth?: number;
  color?: string;
  visible?: boolean;
  showThrough?: boolean;
};

type Instance = {
  bodyToPart?: Matrix4;
  base: Matrix4;
  offset: Offset;
  edges: EdgeMesh;
  hiddenEdges: EdgeMesh;
  edgeStyle: Required<EdgeStyle>;
  /** The unhighlighted edges, only allocated while this instance has highlights. */
  plainEdges?: EdgeLayer;
  /** Edges styled on their own, a mesh for each colour and width. */
  highlights: EdgeHighlight[];
  /** How its surface is drawn: blend and depth modes, sides, a computed look. */
  render: RenderStyle;
  /** The surface mode set on the whole instance: `edges` and `wireframe` change its edges. */
  surface: FaceStyle['surface'];
  /** The face styles `styleInstances` last wrote for it, so it skips the same styles again. */
  written?: string;
  /** The instance's and its faces' styles as last written, for a transition to start from. */
  faceStyles?: { face: FaceStyle; faces: Map<string, FaceStyle> };
  /** The colour and opacity transition running, which a newer one replaces. */
  fade?: object;
  /** Which of its faces are drawn, as last written: a change cuts the section outlines again. */
  shown?: string;
};

type EdgeHighlight = {
  ids: Set<string>;
  color: string;
  width: number;
  layer: EdgeLayer;
  mesh: EdgeMesh;
};

type Body = {
  model: string;
  /** Whether golf checked the body closed: only a closed body gets a section cap. */
  closed: boolean;
  /** golf's box round the body, in its own frame. The geometry's own box is not used: the buffers keep unused vertices at the origin. */
  bounds: Box3;
  buffers: BodyBuffers;
  styles: StyleTexture;
  /** The standard surface material, for instances drawn the default way. */
  material: MeshStandardMaterial;
  /** The material `object` draws with: `material`, or one for the most common `render` key. */
  base: Material;
  baseRender: RenderStyle;
  object: Mesh | InstancedMesh;
  /**
   * For an instanced body whose instances draw in more than one way: a mesh for each other way,
   * of every instance, with the instances it does not draw at zero size; `object` does the same
   * for the instances these draw. Instance numbers, and so the style texture's rows, stay as they
   * are.
   */
  variants: Array<{ render: RenderStyle; object: InstancedMesh; members: Set<number> }>;
  edges: EdgeLayer;
  instances: Instance[];
  /** Whether the instances must be placed again (their bounds too) though none has moved. */
  unplaced?: boolean;
  /** Each instance's matrix as last placed, kept for the depth range each frame. */
  placed?: number[][];
  /** The thickness under each vertex, while an instance has the `thickness` look. */
  thickness?: Float32Array;
};

const SIDES = { front: FrontSide, back: BackSide, double: DoubleSide } as const;

const NO_OFFSET: Offset = { position: [0, 0, 0], rotation: [0, 0, 0] };

export class Scene {
  readonly renderer: WebGLRenderer;
  readonly three = new ThreeScene();
  camera: OrthographicCamera | PerspectiveCamera = new OrthographicCamera(-1, 1, 1, -1, 0.01, 1000);
  background: string;
  private defaultEdgeColor: string = EDGE_COLOR;
  private readonly bodies = new Map<string, Body>();
  /** World bounds only change when a body's box or one of its placements changes. */
  private perspectiveBounds: Box | null = null;
  private perspectiveBoundsStale = true;
  /** Whether a body's shape or the instances' looks changed since thickness was last measured. */
  private thicknessStale = false;
  private frame = 0;
  private width = 1;
  private height = 1;
  private state: CameraState | undefined;
  private observer: ResizeObserver | undefined;
  private animations = new Set<(now: number) => boolean>();
  private readonly animationTime: (frameTime: number) => number;
  private hiddenEdges = false;
  /** Drawn after the scene, into the same canvas; never in a capture. */
  readonly overlays: Array<() => void> = [];
  /** The section planes, their caps and drawn planes. */
  readonly sections: Sections;
  /** Clears the depth before overlays draw; there only while an instance is an overlay. */
  private depthClear: Mesh | undefined;
  /** Outlines round what shows of the instances that have one (`outlines.ts`). */
  private readonly outlines: Outlines;
  /** The ground grid, drawn in the live view only (`grid.ts`). */
  private readonly grid = new Grid();
  /** Run before each draw and capture, with the camera and CSS viewport of that picture. */
  readonly beforeDraw: Array<
    (
      camera: OrthographicCamera | PerspectiveCamera,
      state: CameraState,
      width: number,
      height: number,
    ) => void
  > = [];

  /** `animationTime` maps frame timestamps to animation time; tests can supply a clock they advance. */
  constructor(
    canvas: HTMLCanvasElement,
    background: string = look.background,
    animationTime: (frameTime: number) => number = (now) => now,
  ) {
    this.animationTime = animationTime;
    this.renderer = new WebGLRenderer({
      canvas,
      antialias: true,
      stencil: true,
      preserveDrawingBuffer: true,
    });
    this.renderer.setPixelRatio(globalThis.devicePixelRatio ?? 1);
    this.background = background;
    this.sections = new Sections(
      this.three,
      this.renderer,
      () => this.background,
      new SectionHandles(
        () => this.camera,
        canvas,
        () => this.redraw(),
      ),
    );
    // The section handles draw over the picture, before the view cube.
    this.overlays.push(() => this.sections.handles?.draw(this.renderer));
    this.outlines = new Outlines(this.renderer, this.three);
    this.three.background = new Color(background);
    // Fixed internal lights, fixed in the world: one from the sky and ground, two from the sides.
    this.three.add(new HemisphereLight(0xe6f5ff, 0x293d48, 2));
    for (const [x, y, z, power] of [
      [-80, -110, 160, 2.8],
      [100, 50, 30, 1.1],
    ]) {
      const light = new DirectionalLight(0xffffff, power);
      light.position.set(x, y, z);
      this.three.add(light);
    }
    this.three.add(this.camera);
    this.three.add(this.grid.mesh);
    // When the browser takes the WebGL context away, Three.js keeps every geometry, texture and
    // material, and sends them to the GPU again once the context is back; the scene draws then,
    // as nothing else would ask it to.
    canvas.addEventListener('webglcontextlost', () => this.onContext(true));
    canvas.addEventListener('webglcontextrestored', () => {
      this.onContext(false);
      this.redraw();
    });
    this.resize(canvas.clientWidth || canvas.width, canvas.clientHeight || canvas.height);
    if (typeof ResizeObserver !== 'undefined') {
      this.observer = new ResizeObserver(([entry]) => {
        this.resize(entry.contentRect.width, entry.contentRect.height);
      });
      this.observer.observe(canvas);
    }
  }

  /** Called when the WebGL context is lost (`true`) and when it is back (`false`). */
  onContext: (lost: boolean) => void = () => {};

  /** Keep unstyled edges visible against a dark model and a dark background. */
  setTheme(theme: 'light' | 'dark'): void {
    const next = theme === 'dark' ? '#d5dce5' : EDGE_COLOR;
    for (const body of this.bodies.values()) {
      for (const instance of body.instances) {
        if (instance.edgeStyle.color === this.defaultEdgeColor) instance.edgeStyle.color = next;
      }
    }
    this.defaultEdgeColor = next;
    this.redraw();
  }

  /** Runs `step` each frame, drawing after it, until it returns false. */
  animate(step: (now: number) => boolean): void {
    this.animations.add(step);
    this.redraw();
  }

  /** Draws on the next frame; several calls before it draw once. */
  redraw(): void {
    if (this.frame) {
      return;
    }
    this.frame = requestAnimationFrame((now) => {
      this.frame = 0;
      const time = this.animationTime(now);
      for (const step of this.animations) {
        if (!step(time)) {
          this.animations.delete(step);
        }
      }
      this.draw();
      if (this.animations.size > 0) {
        this.redraw();
      }
    });
  }

  /** Draws now, then the overlays (the view cube). */
  draw(): void {
    if (this.state) {
      this.fitDepth(this.camera, this.state);
    }
    // The sections first: a section outline made again needs the edge resolution below, or its
    // first frame draws its lines over the whole view.
    this.prepareSections();
    this.updateThickness();
    const ratio = this.renderer.getPixelRatio();
    this.setEdgeResolution(this.width * ratio, this.height * ratio, ratio, this.camera);
    (this.three.background as Color).set(this.background);
    if (this.state) {
      this.grid.update(this.camera, this.state, this.width, this.height, ratio);
      for (const before of this.beforeDraw)
        before(this.camera, this.state, this.width, this.height);
    }
    const outlines = this.outlineDraw();
    if (outlines.groups.size > 0) {
      const size = this.renderer.getDrawingBufferSize(new Vector2());
      this.outlines.drawToScreen(this.camera, outlines, size.x, size.y);
    } else {
      this.outlines.release();
      this.renderer.render(this.three, this.camera);
    }
    for (const overlay of this.overlays) {
      overlay();
    }
  }

  /**
   * Sets a camera's depth range to cover everything shown, from the depth of each box corner along
   * the view (`depth-range.ts`), as Cinema does.
   */
  fitDepth(camera: OrthographicCamera | PerspectiveCamera, state: CameraState): void {
    // Each body's own box at each instance's placement and style move: an instance a variant
    // draws (an outline, x-ray or other side) has a zero matrix in the body's own mesh.
    const perspective = camera instanceof PerspectiveCamera;
    const boxes: PlacedBox[] = [];
    if (!perspective || this.perspectiveBoundsStale)
      for (const body of this.bodies.values()) {
        if (body.bounds.isEmpty() || body.instances.length === 0) continue;
        boxes.push({
          min: body.bounds.min.toArray(),
          max: body.bounds.max.toArray(),
          matrices:
            !body.unplaced && body.placed?.length === body.instances.length
              ? body.placed
              : body.instances.map((i) => placed(i).elements),
        });
      }
    if (perspective && this.perspectiveBoundsStale) {
      const all = new Box3();
      const placedBox = new Box3();
      const transformed = new Box3();
      const matrix = new Matrix4();
      for (const box of boxes) {
        placedBox.set(new Vector3(...box.min), new Vector3(...box.max));
        for (const placement of box.matrices)
          all.union(transformed.copy(placedBox).applyMatrix4(matrix.fromArray(placement)));
      }
      this.perspectiveBounds = all.isEmpty()
        ? null
        : {
            min: [all.min.x, all.min.y, all.min.z],
            max: [all.max.x, all.max.y, all.max.z],
          };
      this.perspectiveBoundsStale = false;
    }
    const { near, far } =
      camera instanceof PerspectiveCamera
        ? perspectiveDepthRange(state, this.perspectiveBounds)
        : depthRange(boxes, state.target, state.direction, state.height);
    camera.near = near;
    camera.far = far;
    camera.updateProjectionMatrix();
  }

  /** Tells the edge shaders the size of what they draw into, in device pixels. */
  setEdgeResolution(
    width: number,
    height: number,
    ratio: number,
    camera: OrthographicCamera | PerspectiveCamera,
  ): void {
    const depthOffset = edgeDepthOffset(camera, height);
    for (const body of this.bodies.values()) {
      for (const instance of body.instances) {
        for (const mesh of [instance.edges, instance.hiddenEdges]) {
          if (!mesh.visible) continue;
          const u = mesh.material.uniforms;
          u.resolution.value.set(width, height);
          u.width.value = instance.edgeStyle.strokeWidth * ratio;
          u.depthOffset.value = depthOffset;
          if (mesh.userData.edgeColor !== instance.edgeStyle.color) {
            u.color.value.set(instance.edgeStyle.color);
            mesh.userData.edgeColor = instance.edgeStyle.color;
          }
        }
        for (const h of instance.highlights) {
          if (!h.mesh.visible) continue;
          const u = h.mesh.material.uniforms;
          u.resolution.value.set(width, height);
          u.width.value = h.width * ratio;
          u.depthOffset.value = depthOffset;
          u.color.value.set(h.color);
        }
      }
    }
    for (const { mesh, width: px } of this.sections.outlineMeshes()) {
      const u = mesh.material.uniforms;
      u.resolution.value.set(width, height);
      u.width.value = px * ratio;
      u.depthOffset.value = depthOffset;
    }
  }

  /** Shows or hides the ground grid, on the plane through zero across `upAxis`. */
  setGrid(on: boolean, upAxis: 'z' | 'y'): void {
    if (on === this.grid.on && upAxis === this.grid.axis) return;
    this.grid.on = on;
    this.grid.setUpAxis(upAxis);
    if (!on) this.grid.mesh.visible = false;
    this.redraw();
  }

  /** The camera state last set. */
  get cameraState(): CameraState | undefined {
    return this.state;
  }

  /** The canvas's size in CSS pixels. */
  get size(): { width: number; height: number } {
    return { width: this.width, height: this.height };
  }

  /** Puts the camera where the state says, for the canvas's aspect. */
  setCamera(state: CameraState): void {
    if ((state.projection === 'perspective') !== this.camera instanceof PerspectiveCamera) {
      this.three.remove(this.camera);
      this.camera =
        state.projection === 'perspective' ? new PerspectiveCamera() : new OrthographicCamera();
      this.three.add(this.camera);
    }
    this.state = state;
    placeCamera(this.camera, state, this.width / this.height);
    // The section handles find the arrow under a press with this view, even before the next draw.
    this.sections.handles?.sync();
    this.redraw();
  }

  /** The canvas's size in CSS pixels. */
  resize(width: number, height: number): void {
    this.width = Math.max(1, width);
    this.height = Math.max(1, height);
    this.renderer.setSize(this.width, this.height, false);
    if (this.state) {
      this.setCamera(this.state);
    }
    this.redraw();
  }

  /** Writes a body's change. A new body has one instance where it was made. */
  applyChanges(changes: BodyChanges): ApplyResult {
    const key = bodyKey(changes.model, changes.body);
    let body = this.bodies.get(key);
    if (!body) {
      const buffers = new BodyBuffers();
      const styles = new StyleTexture();
      const material = surfaceMaterial(
        DEFAULT_RENDER,
        () => styles,
        () => this.background,
        DEFAULT_PART_COLOR,
      ) as MeshStandardMaterial;
      const made: Body = {
        model: changes.model,
        closed: changes.closed,
        bounds: new Box3(),
        buffers,
        styles,
        material,
        base: material,
        baseRender: { ...DEFAULT_RENDER },
        object: new Mesh(buffers.geometry, material),
        variants: [],
        edges: new EdgeLayer(),
        instances: [],
      };
      body = made;
      this.bodies.set(key, body);
      this.three.add(body.object);
      this.setInstances(changes.model, changes.body, [new Matrix4().elements]);
    }
    const result = body.buffers.apply(changes);
    body.unplaced = true;
    body.thickness = undefined;
    this.thicknessStale = true;
    body.bounds.set(new Vector3(...changes.bounds.min), new Vector3(...changes.bounds.max));
    this.perspectiveBoundsStale = true;
    if (body.closed !== changes.closed) {
      body.closed = changes.closed;
      this.rebuildSections();
    }
    body.edges.apply(changes);
    // Highlighted and unhighlighted subsets must both follow changes to the body's lines.
    body.instances.forEach((instance, i) => {
      if (instance.highlights.length > 0) {
        const groups = instance.highlights.map((h) => ({
          ids: [...h.ids],
          color: h.color,
          width: h.width,
        }));
        this.setEdgeHighlight(changes.model, changes.body, i, groups);
      }
    });
    body.styles.fit(body.buffers.faceCount, body.instances.length);
    // The faces changed, so the styles must be written again for them: the restyle that follows
    // an edit must not be skipped as already written.
    for (const instance of body.instances) instance.written = undefined;
    this.redraw();
    return result;
  }

  /** Places a body's instances; two or more are drawn by one InstancedMesh. */
  setInstances(
    model: string,
    name: string,
    matrices: number[][],
    bodyToPart?: (number[] | undefined)[],
  ): void {
    const body = this.bodies.get(bodyKey(model, name));
    if (!body) {
      return;
    }
    // Placing every instance is skipped when no matrix or instance count has changed.
    let moved = body.unplaced || body.instances.length !== matrices.length;
    // New edge meshes need the sections' planes, and a new body mesh new caps.
    let rebuild = body.instances.length !== matrices.length;
    while (body.instances.length > matrices.length) {
      const gone = body.instances.pop();
      if (gone) {
        this.clearHighlights(gone, body.edges);
        this.three.remove(gone.edges, gone.hiddenEdges);
        gone.edges.material.dispose();
        gone.hiddenEdges.material.dispose();
      }
    }
    while (body.instances.length < matrices.length) {
      const instance: Instance = {
        base: new Matrix4(),
        offset: NO_OFFSET,
        edges: body.edges.mesh(),
        hiddenEdges: body.edges.mesh(true),
        edgeStyle: {
          strokeWidth: 1,
          color: this.defaultEdgeColor,
          visible: true,
          showThrough: false,
        },
        highlights: [],
        render: { ...DEFAULT_RENDER },
        surface: 'shaded',
      };
      body.instances.push(instance);
      this.three.add(instance.edges, instance.hiddenEdges);
    }
    matrices.forEach((m, i) => {
      const base = body.instances[i].base;
      if (!moved && base.elements.some((v, k) => v !== m[k])) {
        moved = true;
      }
      base.fromArray(m);
      const local = bodyToPart?.[i];
      const previous = body.instances[i].bodyToPart;
      if (local) {
        if (!previous || local.some((v, k) => v !== previous.elements[k])) moved = true;
        body.instances[i].bodyToPart = (previous ?? new Matrix4()).fromArray(local);
      } else if (previous) {
        body.instances[i].bodyToPart = undefined;
        moved = true;
      }
    });
    const wanted = matrices.length >= 2 ? 'instanced' : 'single';
    const current = body.object instanceof InstancedMesh ? 'instanced' : 'single';
    if (wanted !== current || (wanted === 'instanced' && body.object.count !== matrices.length)) {
      this.three.remove(body.object);
      if (body.object instanceof InstancedMesh) {
        body.object.dispose();
      }
      body.object =
        wanted === 'instanced'
          ? new InstancedMesh(body.buffers.geometry, body.base, matrices.length)
          : new Mesh(body.buffers.geometry, body.base);
      body.object.frustumCulled = false;
      this.three.add(body.object);
      moved = true;
      rebuild = true;
    }
    body.styles.fit(body.buffers.faceCount, matrices.length);
    if (moved) {
      this.placeInstances(body);
    }
    if (rebuild) {
      this.updateVariants(body);
    }
  }

  /** Styles faces: of every instance, or of one; every face, or one face by id. */
  setFaceStyle(
    model: string,
    name: string,
    where: { instance?: number; face?: string },
    style: FaceStyle,
  ): void {
    const body = this.bodies.get(bodyKey(model, name));
    if (!body) {
      return;
    }
    const faceIndex = where.face === undefined ? -1 : body.buffers.faceIndexOf(where.face);
    for (const instance of where.instance === undefined
      ? body.instances
      : [body.instances[where.instance]]) {
      if (instance) instance.written = undefined;
    }
    if (where.instance === undefined) {
      if (faceIndex < 0) {
        body.instances.forEach((_, i) => {
          body.styles.setInstance(i, -1, style);
        });
      } else {
        body.styles.setFace(faceIndex, style);
      }
    } else {
      body.styles.setInstance(where.instance, faceIndex, style);
    }
    if (faceIndex < 0 && style.surface) {
      const targets =
        where.instance === undefined ? body.instances : [body.instances[where.instance]];
      for (const instance of targets) {
        instance.surface = style.surface;
      }
    }
    this.updateTransparency(body);
    this.updateEdges(body);
    this.redraw();
  }

  /**
   * Draws an instance's edges with these ids in their own colour and width (CSS pixels), instead
   * of its black edges. Empty `groups` restores all the black edges.
   */
  setEdgeHighlight(
    model: string,
    name: string,
    instance: number,
    groups: Array<{ ids: string[]; color: string; width: number }>,
  ): void {
    const body = this.bodies.get(bodyKey(model, name));
    const target = body?.instances[instance];
    if (!body || !target) {
      return;
    }
    this.clearHighlights(target, body.edges);
    const coloured = new Set(groups.flatMap((group) => group.ids));
    if (coloured.size > 0) {
      target.plainEdges = body.edges.excluding(coloured);
      target.edges.geometry = target.plainEdges.geometry;
      target.hiddenEdges.geometry = target.plainEdges.geometry;
    }
    for (const group of groups.filter((g) => g.ids.length > 0)) {
      const ids = new Set(group.ids);
      const layer = body.edges.subset(ids);
      const mesh = layer.mesh();
      mesh.renderOrder = 3;
      const clip = this.sections.edgeClip(body.model);
      mesh.material.clippingPlanes = clip.planes;
      mesh.material.clipIntersection = clip.union;
      mesh.material.visible = !this.sections.hides(body.model);
      target.highlights.push({ ids, color: group.color, width: group.width, layer, mesh });
      this.three.add(mesh);
    }
    this.placeInstances(body);
    this.updateEdges(body);
    this.redraw();
  }

  private clearHighlights(instance: Instance, edges: EdgeLayer): void {
    instance.edges.geometry = edges.geometry;
    instance.hiddenEdges.geometry = edges.geometry;
    instance.plainEdges?.dispose();
    instance.plainEdges = undefined;
    for (const h of instance.highlights) {
      this.three.remove(h.mesh);
      h.mesh.material.dispose();
      h.layer.dispose();
    }
    instance.highlights = [];
  }

  /** Styles an instance's edges (all instances when `instance` is left out). */
  setEdgeStyle(model: string, name: string, instance: number | undefined, style: EdgeStyle): void {
    const body = this.bodies.get(bodyKey(model, name));
    if (!body) {
      return;
    }
    const targets = instance === undefined ? body.instances : [body.instances[instance]];
    for (const target of targets) {
      Object.assign(target.edgeStyle, style);
    }
    this.updateEdges(body);
    this.redraw();
  }

  /**
   * Moves an instance from where the model places it: its matrix times this move, from the right.
   * `duration` eases from the old move to the new one, in ms.
   */
  setOffset(model: string, name: string, instance: number, offset: Offset, duration = 0): void {
    const body = this.bodies.get(bodyKey(model, name));
    const target = body?.instances[instance];
    if (!body || !target) {
      return;
    }
    const from = target.offset;
    // An instance already where it is asked to be is not placed again, as placing one instance
    // places every instance of the body.
    if (duration <= 0 && !body.unplaced && sameOffset(from, offset)) {
      return;
    }
    if (duration <= 0) {
      target.offset = offset;
      this.placeInstances(body);
      this.redraw();
      return;
    }
    let start: number | undefined;
    this.animations.add((now) => {
      start ??= now;
      const t = Math.min(1, (now - start) / duration);
      const e = t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2;
      const mix = (a: number[], b: number[]) => a.map((v, k) => v + (b[k] - v) * e);
      target.offset = {
        position: mix(from.position, offset.position) as Offset['position'],
        rotation: mix(from.rotation, offset.rotation) as Offset['rotation'],
      };
      this.placeInstances(body);
      return t < 1;
    });
    this.redraw();
  }

  /**
   * Styles and moves every instance of a body, as `setFaceStyle`, `setEdgeStyle` and `setOffset`
   * would for each, then updates the body's transparency, edges and placements once.
   */
  styleInstances(
    model: string,
    name: string,
    rows: Array<{
      face: FaceStyle;
      faces: Array<{ id: string; style: FaceStyle }>;
      edge: EdgeStyle;
      /** Edges in their own colour and width; left out, the instance keeps the ones it has. */
      edges?: Array<{ ids: string[]; color: string; width: number }>;
      /** How the surface is drawn; left out, the default way. */
      render?: RenderStyle;
      offset: Offset;
      duration: number;
    }>,
  ): void {
    const body = this.bodies.get(bodyKey(model, name));
    if (!body) {
      return;
    }
    let moved = body.unplaced ?? false;
    let drawnAnotherWay = false;
    rows.forEach((row, i) => {
      const instance = body.instances[i];
      if (!instance) {
        return;
      }
      // Writing the styles an instance already has changes nothing, so it is skipped.
      // The instance's side is its faces' side, unless a face sets its own.
      const own = { ...row.face, side: row.face.side ?? (row.render ?? DEFAULT_RENDER).side };
      const written = JSON.stringify([own, row.faces]);
      if (instance.written !== written) {
        const from = instance.faceStyles;
        const to = { face: own, faces: new Map(row.faces.map((f) => [f.id, f.style])) };
        const write = (face: FaceStyle, faces: Map<string, FaceStyle>) => {
          body.styles.setInstance(i, -1, face);
          for (const [id, style] of faces) {
            body.styles.setInstance(i, body.buffers.faceIndexOf(id), style);
          }
        };
        instance.fade = undefined;
        if (row.duration > 0 && from) {
          // Colour and opacity ease from what was drawn to the new styles over the duration
          // (Cinema's `transition`); what cannot ease, as being shown or not, changes at once.
          const fade = {};
          instance.fade = fade;
          let start: number | null = null;
          this.animate((now) => {
            if (instance.fade !== fade || !this.bodies.has(bodyKey(model, name))) return false;
            start ??= now;
            const t = Math.min(1, (now - start) / row.duration);
            const faces = new Map(
              [...to.faces].map(([id, style]) => [
                id,
                mixFace(from.faces.get(id) ?? from.face, style, t),
              ]),
            );
            write(mixFace(from.face, to.face, t), faces);
            this.updateTransparency(body);
            this.redraw();
            return t < 1;
          });
          write(
            from.face,
            new Map([...to.faces].map(([id]) => [id, from.faces.get(id) ?? from.face])),
          );
        } else {
          write(to.face, to.faces);
        }
        instance.faceStyles = to;
        instance.written = written;
        const hidden = (style: FaceStyle) =>
          style.visible === false || style.surface === 'wireframe';
        const shown = JSON.stringify([
          hidden(row.face),
          row.faces.filter((f) => hidden(f.style)).map((f) => f.id),
        ]);
        if (instance.shown !== shown) {
          instance.shown = shown;
          this.sections.moved();
        }
      }
      if (row.face.surface) {
        instance.surface = row.face.surface;
      }
      Object.assign(instance.edgeStyle, row.edge);
      if (row.edges) {
        const drawn = instance.highlights.map((h) => ({
          ids: [...h.ids],
          color: h.color,
          width: h.width,
        }));
        if (JSON.stringify(drawn) !== JSON.stringify(row.edges)) {
          this.setEdgeHighlight(model, name, i, row.edges);
        }
      }
      if (row.duration <= 0 && !sameOffset(instance.offset, row.offset)) {
        instance.offset = row.offset;
        moved = true;
      }
      const render = row.render ?? DEFAULT_RENDER;
      if (renderKey(render) !== renderKey(instance.render)) {
        instance.render = { ...render };
        drawnAnotherWay = true;
      }
    });
    if (drawnAnotherWay) {
      this.updateVariants(body);
    }
    this.updateTransparency(body);
    this.updateEdges(body);
    if (moved) {
      this.placeInstances(body);
    }
    rows.forEach((row, i) => {
      if (row.duration > 0) {
        this.setOffset(model, name, i, row.offset, row.duration);
      }
    });
    this.redraw();
  }

  /** Takes a body out of the scene. */
  removeBody(model: string, name: string): void {
    const key = bodyKey(model, name);
    const body = this.bodies.get(key);
    if (body) {
      this.setInstances(model, name, []);
      this.three.remove(body.object);
      for (const v of body.variants) {
        this.three.remove(v.object);
        v.object.dispose();
        disposeSurface(solidOf(v.object));
      }
      if (body.base !== body.material) disposeSurface(body.base);
      body.buffers.geometry.dispose();
      body.edges.dispose();
      disposeSurface(body.material);
      body.styles.texture.dispose();
      this.bodies.delete(key);
      this.perspectiveBoundsStale = true;
      this.rebuildSections();
      this.redraw();
    }
  }

  /** Cuts the bodies at these sections, replacing those set before. */
  setSections(list: readonly SectionDraw[]): void {
    this.sections.set(list);
    this.redraw();
  }

  /**
   * Draws the scene into `target` with `camera`, `width` × `height` device pixels, with outlines
   * where instances have them; gives the target that holds the picture.
   */
  drawInto(
    target: WebGLRenderTarget,
    camera: OrthographicCamera | PerspectiveCamera,
    width: number,
    height: number,
    ratio = this.renderer.getPixelRatio(),
    state = this.state,
  ): { picture: WebGLRenderTarget; dispose(): void } {
    if (state)
      for (const before of this.beforeDraw) before(camera, state, width / ratio, height / ratio);
    this.updateThickness();
    // The grid is a tool of the live view, as the view cube is: not in a picture.
    const grid = this.grid.mesh.visible;
    this.grid.mesh.visible = false;
    try {
      const outlines = this.outlineDraw();
      if (outlines.groups.size === 0) {
        this.renderer.setRenderTarget(target);
        this.renderer.clear();
        this.renderer.render(this.three, camera);
        return { picture: target, dispose: () => {} };
      }
      this.outlines.drawToTarget(camera, outlines, target, width, height, ratio);
      return { picture: target, dispose: () => {} };
    } finally {
      this.grid.mesh.visible = grid;
    }
  }

  /** The meshes to outline by colour, and the bodies' surfaces, which alone can hide an outline. */
  private outlineDraw(): OutlineDraw {
    const groups: OutlineGroups = new Map();
    const surfaces = new Set<Object3D>();
    const front = new Set<Object3D>();
    const add = (color: string | null, object: Object3D) => {
      if (!color || !object.visible) return;
      const list = groups.get(color) ?? [];
      list.push(object);
      groups.set(color, list);
    };
    for (const body of this.bodies.values()) {
      surfaces.add(body.object);
      for (const v of body.variants) surfaces.add(v.object);
      // A slice-only section hides the body: no line round it.
      if (body.instances.length === 0 || this.sections.hides(body.model)) continue;
      add(body.baseRender.outline, body.object);
      if (body.baseRender.outline && body.baseRender.outlineDepth === 'front')
        front.add(body.object);
      for (const v of body.variants) {
        add(v.render.outline, v.object);
        if (v.render.outline && v.render.outlineDepth === 'front') front.add(v.object);
      }
    }
    const keep = new Set<Object3D>(this.depthClear ? [this.depthClear] : []);
    return { groups, surfaces, front, keep };
  }

  /** Makes the section planes and caps ready to draw: before every draw, and before a capture. */
  prepareSections(): void {
    this.sections.prepare(() => this.sectionBodies());
  }

  /** Has the sections give the bodies their planes and make their caps again before the next draw. */
  private rebuildSections(): void {
    this.sections.invalidate();
  }

  private sectionBodies(): SectionBody[] {
    return [...this.bodies.values()].map((body) => ({
      model: body.model,
      object: body.object,
      materials: () =>
        [body.base, ...body.variants.map((v) => solidOf(v.object))].flatMap((m) => {
          const seeThrough = seeThroughOf(m);
          return seeThrough ? [m, seeThrough] : [m];
        }),
      styles: () => body.styles,
      closed: body.closed,
      capVisible: () => body.instances.map((i) => (i.faceStyles?.face.opacity ?? 1) >= 1),
      geometry: body.buffers.geometry,
      placements: () => body.instances.map((instance) => placed(instance)),
      bounds: () => {
        const box = new Box3();
        if (body.bounds.isEmpty()) return box;
        for (const instance of body.instances)
          box.union(body.bounds.clone().applyMatrix4(placed(instance)));
        return box;
      },
      surface: body.material,
      looks: () =>
        body.instances.map((i) => {
          const face = i.faceStyles?.face;
          return {
            color: face?.color ?? '',
            shown: face?.visible !== false && face?.surface !== 'wireframe',
          };
        }),
      edgeMeshes: () => body.instances.map((i) => i.edges),
      edgeMaterials: () =>
        body.instances.flatMap((i) => [
          i.edges.material,
          i.hiddenEdges.material,
          ...i.highlights.map((h) => h.mesh.material),
        ]),
    }));
  }

  /** The placed bodies, including faces that hide faces behind them in a box selection. */
  idDraws(): IdDraw[] {
    this.prepareSections();
    let base = 0;
    const draws: IdDraw[] = [];
    for (const [key, body] of this.bodies) {
      if (this.sections.hides(body.model) || body.instances.length === 0) continue;
      const faceCount = body.buffers.faceCount;
      const faceIds: (string | undefined)[] = Array(faceCount).fill(undefined);
      for (const id of body.buffers.faces().keys()) faceIds[body.buffers.faceIndexOf(id)] = id;
      const draw: IdDraw = {
        geometry: body.buffers.geometry,
        matrices: body.instances.map((instance) => placed(instance)),
        styles: body.styles,
        planes: body.base.clippingPlanes ?? [],
        clipIntersection: body.base.clipIntersection,
        faceCount,
        base,
        model: body.model,
        body: key.slice(body.model.length + 1),
        faceIds,
      };
      draws.push(draw);
      base += faceCount * body.instances.length;
    }
    return draws;
  }

  /** A body's drawn object, for tests and picking. */
  object(model: string, name: string): Mesh | InstancedMesh | undefined {
    return this.bodies.get(bodyKey(model, name))?.object;
  }

  /** A body's buffers. */
  buffers(model: string, name: string): BodyBuffers | undefined {
    return this.bodies.get(bodyKey(model, name))?.buffers;
  }

  /** Each instance's matrix as drawn: the occurrence placement times its style move times the body placement. */
  instanceMatrices(model: string, name: string): Matrix4[] {
    const body = this.bodies.get(bodyKey(model, name));
    return body ? body.instances.map((i) => placed(i)) : [];
  }

  /** Stops drawing and frees the GPU's memory. */
  dispose(): void {
    cancelAnimationFrame(this.frame);
    this.observer?.disconnect();
    this.sections.dispose();
    this.outlines.dispose();
    this.grid.dispose();
    for (const [key, body] of [...this.bodies]) {
      const [model, name] = key.split('\u0000');
      this.removeBody(model, name);
      body.material.dispose();
    }
    this.renderer.dispose();
    // A browser keeps a few WebGL contexts and drops the oldest when one more is made: release this.
    this.onContext = () => {};
    this.renderer.forceContextLoss();
  }

  private placeInstances(body: Body): void {
    body.unplaced = false;
    this.perspectiveBoundsStale = true;
    this.sections.moved();
    const matrices = body.instances.map((i) => placed(i));
    body.placed = matrices.map((m) => m.elements);
    if (body.object instanceof InstancedMesh) {
      // Each mesh draws its own instances; the others are at zero size.
      const drawnElsewhere = new Set(body.variants.flatMap((v) => [...v.members]));
      for (const [object, draws] of [
        [body.object, (i: number) => !drawnElsewhere.has(i)] as const,
        ...body.variants.map((v) => [v.object, (i: number) => v.members.has(i)] as const),
      ]) {
        matrices.forEach((m, i) => {
          object.setMatrixAt(i, draws(i) ? m : ZERO_SIZE);
        });
        object.instanceMatrix.needsUpdate = true;
        object.computeBoundingSphere();
        object.computeBoundingBox();
      }
    } else {
      body.object.matrixAutoUpdate = false;
      body.object.matrix.copy(matrices[0] ?? new Matrix4());
      body.object.matrixWorldNeedsUpdate = true;
      body.object.visible = matrices.length > 0;
    }
    body.instances.forEach((instance, i) => {
      for (const mesh of [
        instance.edges,
        instance.hiddenEdges,
        ...instance.highlights.map((h) => h.mesh),
      ]) {
        mesh.matrix.copy(matrices[i]);
        mesh.matrixWorldNeedsUpdate = true;
      }
    });
  }

  /** Whether every body's edges behind surfaces are drawn too, fainter. */
  get showHiddenEdges(): boolean {
    return this.hiddenEdges;
  }

  set showHiddenEdges(on: boolean) {
    this.hiddenEdges = on;
    for (const body of this.bodies.values()) {
      this.updateEdges(body);
    }
    this.redraw();
  }

  private updateEdges(body: Body): void {
    for (const instance of body.instances) {
      const style = instance.edgeStyle;
      instance.edges.visible = style.visible;
      // `wireframe` draws every edge; `showThrough` adds the hidden ones, fainter.
      instance.hiddenEdges.visible =
        style.visible &&
        (style.showThrough || this.hiddenEdges || instance.surface === 'wireframe');
      if (instance.surface === 'wireframe') {
        instance.hiddenEdges.material.uniforms.opacity.value = 1;
      }
      // An instance drawn over the rest, or through it, draws its edges so too.
      const depth = instance.render.depthMode;
      const lines: Array<[EdgeMesh, number]> = [
        [instance.edges, 1],
        [instance.hiddenEdges, 2],
        ...instance.highlights.map((h): [EdgeMesh, number] => [h.mesh, 3]),
      ];
      for (const [mesh, order] of lines) {
        const hidden = mesh === instance.hiddenEdges;
        mesh.renderOrder = depth === 'normal' ? order : renderOrder(instance.render) + order / 10;
        mesh.material.transparent = hidden || depth !== 'normal';
        mesh.material.depthTest = depth !== 'xray' || hidden;
      }
    }
  }

  /**
   * Measures the thickness of each body an instance draws with the `thickness` look, if its shape
   * changed, and gives each such material its range: its own, or that of every body drawn with the
   * look. A body with the look no more drops its values.
   */
  updateThickness(): void {
    if (!this.thicknessStale) return;
    this.thicknessStale = false;
    const looks: Array<{ body: Body; look: ThicknessLook }> = [];
    for (const body of this.bodies.values()) {
      const materials = [body.base, ...body.variants.map((v) => solidOf(v.object))];
      const own = materials.flatMap((m) =>
        m.userData.thickness ? [m.userData.thickness as ThicknessLook] : [],
      );
      if (own.length === 0) {
        if (body.thickness) {
          body.buffers.geometry.dispose();
          body.buffers.geometry.deleteAttribute('thickness');
          body.thickness = undefined;
        }
        continue;
      }
      body.thickness ??= setThickness(body.buffers.geometry);
      for (const look of own) looks.push({ body, look });
    }
    const auto = new Set<Float32Array>();
    for (const { body, look } of looks) {
      if (!look.range && body.thickness) auto.add(body.thickness);
    }
    const shared = thicknessRange(...auto);
    for (const { look } of looks) {
      const [min, max] = look.range ? [look.range.min, look.range.max] : (shared ?? [0, 1]);
      look.uniforms.thicknessRange.value.set(min, max);
    }
  }

  private updateVariants(body: Body): void {
    this.thicknessStale = true;
    for (const v of body.variants) {
      this.three.remove(v.object);
      v.object.dispose();
      disposeSurface(solidOf(v.object));
    }
    body.variants = [];
    const keys = body.instances.map((i) => renderKey(i.render));
    const counts = new Map<string, number>();
    for (const k of keys) counts.set(k, (counts.get(k) ?? 0) + 1);
    const plain = renderKey(DEFAULT_RENDER);
    let baseKey = plain;
    for (const [k, n] of counts) {
      if (n > (counts.get(baseKey) ?? 0)) baseKey = k;
    }
    const make = (render: RenderStyle) =>
      surfaceMaterial(
        render,
        () => body.styles,
        () => this.background,
        DEFAULT_PART_COLOR,
      );
    if (body.base !== body.material) disposeSurface(body.base);
    body.baseRender = { ...(body.instances[keys.indexOf(baseKey)]?.render ?? DEFAULT_RENDER) };
    body.base = baseKey === plain ? body.material : make(body.baseRender);
    body.object.material = body.base;
    body.object.renderOrder = renderOrder(body.baseRender);
    if (body.object instanceof InstancedMesh) {
      for (const k of counts.keys()) {
        if (k === baseKey) continue;
        const render = { ...body.instances[keys.indexOf(k)].render };
        const object = new InstancedMesh(
          body.buffers.geometry,
          make(render),
          body.instances.length,
        );
        object.frustumCulled = false;
        object.renderOrder = renderOrder(render);
        const members = new Set(keys.flatMap((x, i) => (x === k ? [i] : [])));
        body.variants.push({ render, object, members });
        this.three.add(object);
      }
    }
    this.updateTransparency(body);
    this.placeInstances(body);
    this.updateEdges(body);
    this.updateDepthClear();
    this.rebuildSections();
    this.redraw();
  }

  /**
   * While a body has see-through faces, each of its meshes draws two groups over the same
   * triangles: its standard surface's faces drawn opaque, in the opaque pass unless its blend or
   * depth mode makes it transparent, then the see-through faces, in the transparent pass without
   * writing depth. Otherwise each draws its surface alone. A standard surface draws the sides its
   * faces draw (`StyleTexture.sides`); the shader leaves out the side each face does not.
   */
  private updateTransparency(body: Body): void {
    const split = body.styles.transparent;
    const side = SIDES[body.styles.sides];
    for (const [object, solid] of [
      [body.object, body.base] as const,
      ...body.variants.map((v) => [v.object, solidOf(v.object)] as const),
    ]) {
      const seeThrough = seeThroughOf(solid);
      object.material = split && seeThrough ? [solid, seeThrough] : solid;
      if (seeThrough) {
        for (const material of [solid, seeThrough]) {
          // The side is compiled into the program (DOUBLE_SIDED, FLIP_SIDED), so it is made again.
          if (material.side === side) continue;
          material.side = side;
          material.needsUpdate = true;
        }
      }
    }
  }

  /** While any instance is drawn as an overlay, the depth is cleared before overlays draw. */
  private updateDepthClear(): void {
    const wanted = [...this.bodies.values()].some((b) =>
      b.instances.some((i) => i.render.depthMode === 'overlay'),
    );
    if (wanted && !this.depthClear) {
      // A triangle of zero size that draws nothing; drawing it clears the depth.
      const geometry = new BufferGeometry();
      geometry.setAttribute('position', new Float32BufferAttribute([0, 0, 0, 0, 0, 0, 0, 0, 0], 3));
      const marker = new Mesh(
        geometry,
        new MeshBasicMaterial({ transparent: true, depthWrite: false, colorWrite: false }),
      );
      marker.renderOrder = DEPTH_CLEAR_ORDER;
      marker.frustumCulled = false;
      marker.onBeforeRender = (renderer) => renderer.clearDepth();
      this.depthClear = marker;
      this.three.add(marker);
    } else if (!wanted && this.depthClear) {
      this.three.remove(this.depthClear);
      this.depthClear.geometry.dispose();
      (this.depthClear.material as Material).dispose();
      this.depthClear = undefined;
    }
  }
}

/**
 * Sets the lens and pose for a camera at the given picture aspect. Orthographic cameras stay on
 * the target; perspective cameras sit at the real eye. Clipping is set separately by fitDepth.
 */
export function placeCamera(
  c: OrthographicCamera | PerspectiveCamera,
  state: CameraState,
  aspect: number,
): void {
  if (c instanceof PerspectiveCamera) {
    c.fov = state.fov ?? 50;
    c.aspect = state.viewOffset ? state.viewOffset.fullWidth / state.viewOffset.fullHeight : aspect;
    c.filmGauge = state.filmGauge ?? 35;
    c.filmOffset = state.filmOffset ?? 0;
    if (state.viewOffset) {
      const v = state.viewOffset;
      c.setViewOffset(v.fullWidth, v.fullHeight, v.x, v.y, v.width, v.height);
    } else c.clearViewOffset();
  } else {
    const half = state.height / 2;
    c.left = -half * aspect;
    c.right = half * aspect;
    c.top = half;
    c.bottom = -half;
  }
  const [tx, ty, tz] = state.target;
  const [dx, dy, dz] = state.direction;
  const distance =
    c instanceof PerspectiveCamera
      ? (state.distance ?? state.height / (2 * Math.tan(((state.fov ?? 50) * Math.PI) / 360)))
      : 0;
  c.position.set(tx - dx * distance, ty - dy * distance, tz - dz * distance);
  c.up.set(state.up[0], state.up[1], state.up[2]);
  c.lookAt(tx + dx, ty + dy, tz + dz);
  c.updateProjectionMatrix();
  c.updateMatrixWorld();
}

/** An instance's matrix: occurrence placement times style move times body placement. */
function placed(instance: Instance): Matrix4 {
  const [x, y, z] = instance.offset.position;
  const [rx, ry, rz] = instance.offset.rotation.map((d) => (d * Math.PI) / 180);
  const move = new Matrix4().makeRotationFromEuler(new Euler(rx, ry, rz, 'XYZ'));
  move.setPosition(x, y, z);
  const parent = instance.base.clone().multiply(move);
  return instance.bodyToPart ? parent.multiply(instance.bodyToPart) : parent;
}

const bodyKey = (model: string, body: string) => `${model}\u0000${body}`;

/**
 * A face style `t` of the way from `a` to `b`: the colour, where both have one, and the opacity
 * eased; the rest is `b`'s.
 */
function mixFace(a: FaceStyle, b: FaceStyle, t: number): FaceStyle {
  const s = t * t * (3 - 2 * t);
  const colour =
    a.color && b.color && a.color !== b.color
      ? `#${new Color(a.color).lerp(new Color(b.color), s).getHexString()}`
      : b.color;
  const opacity =
    a.opacity !== undefined && b.opacity !== undefined
      ? a.opacity + (b.opacity - a.opacity) * s
      : b.opacity;
  return { ...b, color: colour, opacity };
}

/** The matrix of an instance a mesh does not draw. */
const ZERO_SIZE = new Matrix4().makeScale(0, 0, 0);

const sameOffset = (a: Offset, b: Offset) =>
  a.position.every((v, k) => v === b.position[k]) &&
  a.rotation.every((v, k) => v === b.rotation[k]);
