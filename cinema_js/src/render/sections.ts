// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Section planes in Three.js. Each body's material, and its instances' edge materials,
// take the planes that apply to its model (Three.js's clipping planes for each material). A section
// with a cap colour fills where it cuts a closed body, by the stencil method: the cut bodies' back
// faces add one to the stencil and their front faces take one away, both clipped by that plane
// only; then a quad on the plane draws where the stencil is not zero, clipped by the other planes,
// and the stencil is cleared for the next section. Solids get caps only where every mesh opening
// is entirely on the cut-away side of that section.
// A section can also draw its plane, faded by in-plane distance from its cross-section. A `sliceOnly` section
// hides the surfaces and edges of the models it cuts (their materials are not drawn), but its
// stencil meshes still count them, so
// its caps show alone.
//
// Ordinary sections all have to keep a point; at least one union section must also keep it when
// any apply. Per-material shader tests express both groups. Caps and cut outlines are grouped by
// model, and ghosts use the complement of the surface test.

import {
  AlwaysStencilFunc,
  BackSide,
  Box3,
  BufferAttribute,
  type BufferGeometry,
  Color,
  CustomBlending,
  DataTexture,
  DecrementWrapStencilOp,
  DoubleSide,
  FloatType,
  FrontSide,
  IncrementWrapStencilOp,
  InstancedBufferAttribute,
  type InstancedBufferGeometry,
  InstancedMesh,
  LinearFilter,
  type Material,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  NotEqualStencilFunc,
  type Object3D,
  OneFactor,
  OneMinusSrcAlphaFactor,
  Plane,
  PlaneGeometry,
  Quaternion,
  RedFormat,
  ReplaceStencilOp,
  RGBAFormat,
  ShaderMaterial,
  SrcAlphaFactor,
  type Scene as ThreeScene,
  Vector3,
  type WebGLRenderer,
  ZeroFactor,
} from 'three';
import { look } from '../core/look.ts';
import { EdgeLayer } from './edges.ts';
import { copySectionClip, type SectionClip, sectionClip } from './section-clip.ts';
import { type PlaneCut, sectionField } from './section-field.ts';
import type { SectionHandles } from './section-handles.ts';
import { cut, type Segments } from './section-outline.ts';
import { type StyleTexture, useStyleTexture } from './style-texture.ts';

/** A section as the drawing layer takes it. */
export type SectionDraw = {
  /** `[nx, ny, nz, d]`, the normal of unit length: it keeps the points where `n·p >= d`. */
  plane: readonly number[];
  /** The models it cuts; `null` for every model. */
  models: readonly string[] | null;
  /** The cap colour, `#rrggbb`, `'part'` for instance colours, or `null` for no cap. */
  cap: string | 'part' | null;
  /** Whether the edges stay whole; otherwise the plane cuts them too. */
  keepEdges: boolean;
  /** Whether the plane is drawn. */
  show: boolean;
  /** The line round each cut, `#rrggbb` and a width in CSS pixels; `null` for none. */
  outline: { color: string; width: number } | null;
  /** Draw the translation arrow and rotation rings. */
  handle?: boolean;
  /** Whether the models it cuts are hidden, so that only its caps and outline show. */
  sliceOnly?: boolean;
  /** Draw diagonal hatching on the cut material. */
  hatch?: boolean;
  /** The cap's metalness and roughness, 0 to 1. */
  capMetalness?: number;
  capRoughness?: number;
  /** Whether it keeps, with the other union sections that cut a model, what any of them keeps. */
  union?: boolean;
  /** Whether what the sections cut away from its models is drawn faint, with no cap. */
  ghost?: boolean;
};

/** Identity and drag position supplied by the viewer, independently of drawing options. */
export type SectionUpdate = {
  keys?: readonly object[];
  index?: number;
  pivot?: readonly number[];
};

/** The colour of a drawn plane. */
export const PLANE_COLOR = '#3d7fd9';

function planeUniforms() {
  const texture = new DataTexture(new Uint8Array([255]), 1, 1, RedFormat);
  texture.minFilter = texture.magFilter = LinearFilter;
  texture.needsUpdate = true;
  return { sectionDistance: { value: texture } };
}

type PlaneMaterial = MeshBasicMaterial & { field: ReturnType<typeof planeUniforms> };

/** A translucent, double-sided plane faded by distance within the plane to its cut region. */
export function sectionPlaneMaterial(): PlaneMaterial {
  const material = Object.assign(
    new MeshBasicMaterial({
      color: new Color(PLANE_COLOR),
      // Blend in the opaque queue: after bodies but before caps, which must keep their colour.
      transparent: false,
      blending: CustomBlending,
      blendSrc: SrcAlphaFactor,
      blendDst: OneMinusSrcAlphaFactor,
      blendSrcAlpha: ZeroFactor,
      blendDstAlpha: OneFactor,
      opacity: 0.22,
      depthWrite: false,
      side: DoubleSide,
    }),
    { field: planeUniforms() },
  );
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, material.field);
    // The quad covers the field's bounds, so its local UVs map directly to the texture.
    shader.vertexShader = shader.vertexShader
      .replace('#include <common>', '#include <common>\nvarying vec2 vSectionUv;')
      .replace('#include <begin_vertex>', '#include <begin_vertex>\nvSectionUv = uv;');
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        '#include <common>\nuniform sampler2D sectionDistance;\nvarying vec2 vSectionUv;',
      )
      .replace(
        '#include <color_fragment>',
        `#include <color_fragment>
float distanceToCut = texture2D(sectionDistance, vSectionUv).r;
diffuseColor.a *= 1.0 - smoothstep(0.0, 1.0, distanceToCut);`,
      );
  };
  material.addEventListener('dispose', () => material.field.sectionDistance.value.dispose());
  return material;
}

/**
 * The triangles of each face of a geometry, as index lists, made again when its index or face
 * attribute changes. A highlight outlines one face's cut: cutting only that face's triangles, not
 * the whole body's for each face, keeps a large selection cheap to move a section through.
 */
const faceTriangleLists = new WeakMap<
  BufferGeometry,
  { index: unknown; faces: unknown; versions: string; lists: Map<number, Uint32Array> }
>();
function faceTriangles(geometry: BufferGeometry, face: number): Uint32Array | undefined {
  const index = geometry.getIndex();
  const faces = geometry.getAttribute('faceIndex');
  if (!index || !(faces instanceof BufferAttribute)) return undefined;
  const versions = `${index.version} ${faces.version}`;
  let entry = faceTriangleLists.get(geometry);
  if (!entry || entry.index !== index || entry.faces !== faces || entry.versions !== versions) {
    const grouped = new Map<number, number[]>();
    const ids = index.array;
    for (let t = 0; t + 2 < ids.length; t += 3) {
      const own = faces.getX(ids[t]);
      let list = grouped.get(own);
      if (!list) {
        list = [];
        grouped.set(own, list);
      }
      list.push(ids[t], ids[t + 1], ids[t + 2]);
    }
    entry = {
      index,
      faces,
      versions,
      lists: new Map([...grouped].map(([own, list]) => [own, Uint32Array.from(list)])),
    };
    faceTriangleLists.set(geometry, entry);
  }
  return entry.lists.get(face) ?? new Uint32Array();
}

/** What the sections need of a body. */
export type SectionBody = {
  model: string;
  object: Mesh | InstancedMesh;
  /** Every material the body's surface draws with. */
  materials: () => Material[];
  styles: () => StyleTexture;
  /** Whether the B-rep is a solid. */
  closed: boolean;
  /** Open triangle-side endpoints, in the body's frame. */
  openings?: Float32Array;
  /** Whether each instance is opaque, regardless of highlighted faces. */
  capVisible: () => boolean[];
  /** The box round every instance, in the world, from golf's bounds of the body. */
  bounds: () => Box3;
  /** The body's triangles, in its own frame. */
  geometry: BufferGeometry;
  /** Where each instance is placed. */
  placements: () => Matrix4[];
  /** Every edge material of every instance. */
  edgeMaterials: () => Material[];
  /** The body's own surface material, which a ghost draws a faint copy of. */
  surface: MeshStandardMaterial;
  /**
   * Each instance's own colour (`''` for the body's) and whether it is shown, without the styles of
   * its faces: a ghost draws these alone.
   */
  looks: () => Array<{ color: string; shown: boolean }>;
  /** The mesh of each instance's edges, which a ghost draws a faint copy of. */
  edgeMeshes: () => Array<Mesh<InstancedBufferGeometry, ShaderMaterial>>;
};

/** Whether this solid's mesh openings are all strictly on the cut-away side of the plane. */
export function canCap(
  body: Pick<SectionBody, 'closed' | 'openings'>,
  matrix: Matrix4,
  plane: readonly number[],
): boolean {
  if (!body.closed) return false;
  const point = new Vector3();
  const openings = body.openings;
  for (let i = 0; openings && i < openings.length; i += 3) {
    point.fromArray(openings, i).applyMatrix4(matrix);
    const distance = plane[0] * point.x + plane[1] * point.y + plane[2] * point.z - plane[3];
    // Touching the plane is not safely cut away. Non-finite points also prevent a cap.
    if (!(distance < -1e-6)) return false;
  }
  return true;
}

/** The highlights of the pointer and of the selection. */
export type HighlightLayer = 'selection' | 'hover';

/**
 * The caps of one instance of the body drawn by `object`, in `color`: every cap, or only that of
 * section `section` (an index).
 */
export type CapHighlight = { object: Object3D; instance: number; section?: number; color: string };

/** Where the caps of one instance of the body drawn by `object` meet its face `face` (an index). */
export type CutHighlight = { object: Object3D; instance: number; face: number; color: string };

/** A section's cap for one model it cuts, and the gap in draw order before the next cap starts. */
type Cap = {
  index: number;
  model: string;
  cap: Mesh;
  gap: number;
  body?: SectionBody;
  instances?: ReadonlySet<number>;
};

/** Group a body's instances by their displayed colour for separate stencil passes. */
export function capColorGroups(
  body: Pick<SectionBody, 'looks' | 'surface'>,
): Array<{ color: string; instances: Set<number> }> {
  const groups = new Map<string, Set<number>>();
  body.looks().forEach(({ color }, index) => {
    const own = color || `#${body.surface.color.getHexString()}`;
    if (!groups.has(own)) groups.set(own, new Set());
    groups.get(own)?.add(index);
  });
  return [...groups].map(([color, instances]) => ({ color, instances }));
}

/** The order of a section's draws: after the opaque bodies (0), before the edges (1). */
const ORDER = 0.1;

export class Sections {
  private list: SectionDraw[] = [];
  private planes: Plane[] = [];
  private keys: readonly object[] = [];
  private readonly pivots = new WeakMap<object, Vector3>();
  private readonly boxes = new WeakMap<object, Box3>();
  /** Each plane turned round: it keeps what the plane cuts away. */
  private flipped: Plane[] = [];
  /** The stencil meshes, caps and drawn planes of the sections, made again when they change. */
  private parts: Object3D[] = [];
  /** For each section, its cap and drawn plane, placed by `place`. */
  private quads: Array<{ index: number; meshes: Mesh[] }> = [];
  private drawnPlanes = new Map<number, Mesh<PlaneGeometry, PlaneMaterial>>();
  /** Each section's caps, one for each model it cuts. */
  private caps: Cap[] = [];
  /** What each layer highlights: drawn in this order, so the hover goes over the selection. */
  private highlights: Record<HighlightLayer, { caps: CapHighlight[]; cuts: CutHighlight[] }> = {
    selection: { caps: [], cuts: [] },
    hover: { caps: [], cuts: [] },
  };
  /** The highlighted caps' stencil meshes and cap copies, made again when they change. */
  private hoverParts: Mesh[] = [];
  /** The highlighted cuts, outlined in their colours over everything: cut again when placed. */
  private hoverOutlines: Array<{
    index: number;
    body: SectionBody;
    instance: number;
    /** The one face whose cut it outlines; every face when left out. */
    face?: number;
    layer: EdgeLayer;
    mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>;
  }> = [];
  private hoverDirty = false;
  /**
   * Whether only the highlight outlines must be cut again: after the highlights change, when no
   * plane or body moved, so the sections' own outlines stay as they are.
   */
  private hoverStale = false;
  /** The stencil meshes, each with its body and section: drawn only where the plane cuts the body. */
  private stencils: Array<{ mesh: Mesh; body: SectionBody; index: number }> = [];
  /** The outline of each section that has one: cut again whenever the section is placed. */
  private outlines: Array<{
    index: number;
    model: string;
    layer: EdgeLayer;
    mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>;
  }> = [];
  private stale = true;
  /** Whether the bodies' planes and the caps must be made again before the next draw. */
  private dirty = false;
  private partColors = '';
  /** The edge colour in wireframe mode; null when caps are filled normally. */
  private wireframeColor: string | null = null;
  /**
   * Whether the planes are the renderer's own, for everything drawn: when every section cuts every
   * model and its edges, with no cap and no drawn plane, as `setSection` does. Three.js then moves
   * the planes into the camera's frame once a frame, not once for each object; the overlays are cut
   * too. Otherwise each material takes the planes that cut it.
   */
  private global = false;
  private readonly three: ThreeScene;
  private readonly renderer: WebGLRenderer;
  private readonly background: () => string;
  /** The sections' drag handles; none in a scene with no canvas to drag on. */
  readonly handles: SectionHandles | null;

  constructor(
    three: ThreeScene,
    renderer: WebGLRenderer,
    background: () => string,
    handles: SectionHandles | null = null,
  ) {
    this.three = three;
    this.renderer = renderer;
    this.background = background;
    this.handles = handles;
  }

  get sections(): readonly SectionDraw[] {
    return this.list;
  }

  /** Wireframe sections draw their cut boundaries but do not fill their caps. */
  setWireframe(color: string | null): void {
    if (color === this.wireframeColor) return;
    this.wireframeColor = color;
    this.dirty = true;
  }

  /**
   * Whether every ordinary section and at least one union section (when present) keep a point.
   */
  keeps(model: string, point: readonly number[]): boolean {
    const p = new Vector3(...point);
    const cutting = this.cutting(model);
    const keeps = (i: number) => this.planes[i].distanceToPoint(p) >= -1e-6;
    const union = cutting.filter((i) => this.list[i].union);
    return (
      cutting.filter((i) => !this.list[i].union).every(keeps) &&
      (union.length === 0 || union.some(keeps))
    );
  }

  /** The indices of the sections that cut the bodies of `model`. */
  private cutting(model: string): number[] {
    return this.list.flatMap((s, i) => (applies(s, model) ? [i] : []));
  }

  private clip(indices: readonly number[]): SectionClip {
    return {
      ordinary: indices.filter((i) => !this.list[i].union).map((i) => this.planes[i]),
      union: indices.filter((i) => this.list[i].union).map((i) => this.planes[i]),
    };
  }

  pivot(index: number): number[] | undefined {
    return this.pivots.get(this.keys[index])?.toArray();
  }

  /** The planes that cut the faces of a body of `model`; none where they are the renderer's own. */
  bodyClip(model: string): SectionClip {
    if (this.global) return { ordinary: [], union: [] };
    return this.clip(this.cutting(model));
  }

  /** Whether a section hides the bodies of `model`, so that only its slice shows. */
  hides(model: string): boolean {
    return this.list.some((s) => s.sliceOnly && applies(s, model));
  }

  set(list: readonly SectionDraw[], update: SectionUpdate = {}): void {
    const keys = update.keys ?? list.map((_, i) => this.keys[i] ?? {});
    list.forEach((s, i) => {
      const plane = new Plane(new Vector3(...s.plane.slice(0, 3)), -s.plane[3]);
      const pivot = this.pivots.get(keys[i]);
      if (update.index === i && update.pivot) {
        this.pivots.set(keys[i], new Vector3(...update.pivot));
      } else if (pivot) {
        plane.projectPoint(pivot, pivot);
      }
    });
    const sameKeys = keys.length === this.keys.length && keys.every((k, i) => k === this.keys[i]);
    this.keys = keys;
    // Only planes moved, as while a section is dragged: every material holds the same Plane
    // objects, so they change in place, and the caps and outlines are placed and cut again,
    // without making their meshes again.
    const shape = (all: readonly SectionDraw[]) =>
      JSON.stringify(all.map((s) => ({ ...s, plane: null })));
    if (
      sameKeys &&
      list.length > 0 &&
      list.length === this.list.length &&
      shape(list) === shape(this.list)
    ) {
      list.forEach((s, i) => {
        this.list[i] = { ...s };
        this.planes[i].normal.set(s.plane[0], s.plane[1], s.plane[2]);
        this.planes[i].constant = -s.plane[3];
        this.flipped[i].copy(this.planes[i]).negate();
      });
      this.stale = true;
      return;
    }
    this.list = list.map((s) => ({ ...s }));
    this.planes = this.list.map(
      (s) => new Plane(new Vector3(s.plane[0], s.plane[1], s.plane[2]), -s.plane[3]),
    );
    this.flipped = this.planes.map((p) => p.clone().negate());
    this.global = this.list.every(
      (s) =>
        s.models === null &&
        !s.keepEdges &&
        s.cap === null &&
        !s.show &&
        s.outline === null &&
        !s.handle &&
        !s.sliceOnly &&
        !s.union &&
        !s.ghost,
    );
    this.renderer.clippingPlanes = this.global ? this.planes : [];
    this.renderer.localClippingEnabled = !this.global && this.list.length > 0;
    this.dirty = true;
  }

  /** Marks the bodies' planes and the caps to be made again: after bodies come, go or change kind. */
  invalidate(): void {
    if (this.list.length > 0 || this.parts.length > 0) this.dirty = true;
  }

  /**
   * The planes that cut the edges of a body of `model`, as its own, and whether an edge is kept
   * where any of them keeps it. A union section that keeps edges whole keeps every edge.
   */
  edgeClip(model: string): SectionClip {
    if (this.global) return { ordinary: [], union: [] };
    const cutting = this.cutting(model);
    const wholeUnion = cutting.some((i) => this.list[i].union && this.list[i].keepEdges);
    return this.clip(
      cutting.filter((i) => !this.list[i].keepEdges && !(wholeUnion && this.list[i].union)),
    );
  }

  /** Before a draw: makes the planes and caps again if they changed, and places the caps. */
  prepare(bodies: () => Iterable<SectionBody>): void {
    // Instance attributes must be updated before Three.js builds its draw list.
    const syncInstances = () => {
      for (const mesh of [...this.stencils.map(({ mesh }) => mesh), ...this.hoverParts])
        (mesh.userData.syncSectionInstances as (() => void) | undefined)?.();
    };
    // Old stencil callbacks may name a section that was just removed.
    if (!this.dirty) syncInstances();
    // Stale: a plane or a body moved. The stencil meshes, caps, drawn planes and outlines are all
    // placed again; a section with only an outline has no quad, and its outline must still move.
    if (
      !this.dirty &&
      !this.stale &&
      !this.hoverDirty &&
      !this.hoverStale &&
      !this.list.some((s) => s.cap === 'part')
    )
      return;
    const all = [...bodies()];
    if (this.list.some((s) => s.cap === 'part')) {
      const colors = JSON.stringify(
        all
          .filter(
            (body) =>
              body.closed && this.list.some((s) => s.cap === 'part' && applies(s, body.model)),
          )
          .map((body) => [
            body.model,
            body.surface.color.getHexString(),
            body.looks().map((look) => look.color),
          ]),
      );
      if (colors !== this.partColors) {
        this.partColors = colors;
        this.dirty = true;
      }
    }
    if (this.dirty) this.rebuild(all);
    if (this.hoverDirty) this.rebuildHover(all);
    if (this.stale) this.place(all);
    else if (this.hoverStale) this.cutHoverOutlines();
    syncInstances();
  }

  /** Frees the sections' meshes, outlines and handles. */
  dispose(): void {
    this.list = [];
    this.planes = [];
    this.flipped = [];
    this.highlights = { selection: { caps: [], cuts: [] }, hover: { caps: [], cuts: [] } };
    this.rebuild([]);
    this.rebuildHover([]);
    this.handles?.dispose();
  }

  private rebuild(bodies: Iterable<SectionBody>): void {
    this.dirty = false;
    for (const part of this.parts) {
      part.removeFromParent();
      if (part instanceof Mesh) {
        (part.material as Material).dispose();
        if (part.geometry instanceof PlaneGeometry) part.geometry.dispose();
      }
    }
    this.parts = [];
    this.quads = [];
    this.drawnPlanes.clear();
    this.stencils = [];
    this.caps = [];
    this.hoverDirty = true;
    for (const { layer } of this.outlines) layer.dispose();
    this.outlines = [];
    const all = [...bodies];
    for (const body of all) {
      const cut = this.global ? [] : this.cutting(body.model);
      const clip = this.clip(cut);
      const shown = !this.hides(body.model);
      for (const material of body.materials()) {
        sectionClip(material, clip);
        material.visible = shown;
      }
      const edges = this.edgeClip(body.model);
      for (const material of body.edgeMaterials()) {
        sectionClip(material, edges);
        material.visible = shown;
      }
      if (shown && cut.some((i) => this.list[i].ghost)) this.ghost(body, clip);
    }
    // The other sections that cut everything a section cuts also cut its cap and its outline. Of
    // union sections, the others keep the cap only where they cut away: where it bounds what is kept.
    const othersOf = (index: number, model: string): SectionClip => {
      const others = this.cutting(model).filter((i) => i !== index);
      if (!this.list[index].union) return this.clip(others);
      return {
        ordinary: others.map((i) => (this.list[i].union ? this.flipped[i] : this.planes[i])),
        union: [],
      };
    };
    this.list.forEach((section, index) => {
      const meshes: Mesh[] = [];
      const models = [...new Set(all.filter((b) => applies(section, b.model)).map((b) => b.model))];
      for (const model of models) {
        if (section.outline) {
          const layer = new EdgeLayer();
          const mesh = layer.mesh();
          mesh.name = 'section outline';
          mesh.material.uniforms.color.value.set(this.wireframeColor ?? section.outline.color);
          // Its own plane does not cut it: the outline lies on that plane.
          sectionClip(mesh.material, othersOf(index, model));
          mesh.renderOrder = 1;
          this.outlines.push({ index, model, layer, mesh });
          this.add(mesh);
        }
        const order = ORDER + (index + models.indexOf(model) / Math.max(models.length, 1)) * 0.01;
        const closed = all.filter((b) => b.closed && b.model === model);
        if (section.cap !== null && closed.length > 0 && this.wireframeColor === null) {
          const groups =
            section.cap === 'part'
              ? closed.flatMap((body) => capColorGroups(body).map((group) => ({ ...group, body })))
              : [{ color: section.cap, body: undefined, instances: undefined }];
          const gap = 0.005 / Math.max(models.length, 1) / Math.max(groups.length, 1);
          groups.forEach((group, groupIndex) => {
            const groupOrder =
              order + groupIndex * (0.01 / Math.max(models.length, 1) / Math.max(groups.length, 1));
            for (const body of group.body ? [group.body] : closed) {
              for (const mesh of this.stencilPair(body, index, groupOrder, group.instances)) {
                this.parts.push(mesh);
                this.stencils.push({ mesh, body, index });
              }
            }
            const others = othersOf(index, model);
            const cap = new Mesh(
              new PlaneGeometry(1, 1),
              new MeshStandardMaterial({
                color: new Color(group.color),
                metalness: section.capMetalness ?? 0.16,
                roughness: section.capRoughness ?? 0.7,
                side: DoubleSide,
                stencilWrite: true,
                stencilRef: 0,
                stencilFunc: NotEqualStencilFunc,
                stencilFail: ReplaceStencilOp,
                stencilZFail: ReplaceStencilOp,
                stencilZPass: ReplaceStencilOp,
              }),
            );
            if (section.hatch) {
              cap.material.onBeforeCompile = (shader) => {
                shader.fragmentShader = shader.fragmentShader.replace(
                  '#include <color_fragment>',
                  `#include <color_fragment>
              float stripe = abs(fract((gl_FragCoord.x + gl_FragCoord.y) / 16.0) - 0.5);
              diffuseColor.rgb *= mix(0.45, 1.0, smoothstep(0.025, 0.105, stripe));`,
                );
              };
            }
            sectionClip(cap.material, others);
            cap.name = 'section cap';
            // A single non-instanced solid can carry its identity through the cap depth pass.
            if (closed.length === 1 && !(closed[0].object instanceof InstancedMesh)) {
              cap.userData.thicknessBody = closed[0].object;
            }
            cap.renderOrder = groupOrder + gap;
            // Pixels the other planes clip keep their count, so the next section starts from zero.
            cap.onAfterRender = (renderer) => renderer.clearStencil();
            cap.frustumCulled = false;
            meshes.push(cap);
            this.add(cap);
            this.caps.push({
              index,
              model,
              cap,
              gap,
              body: group.body,
              instances: group.instances,
            });
          });
        }
      }
      if (section.show) {
        const plane = new Mesh(new PlaneGeometry(1, 1), sectionPlaneMaterial());
        plane.name = 'section plane';
        plane.renderOrder = ORDER * 0.5;
        plane.frustumCulled = false;
        this.drawnPlanes.set(index, plane);
        meshes.push(plane);
        this.add(plane);
      }
      if (meshes.length) this.quads.push({ index, meshes });
    });
    const handled = this.list.flatMap((s, index) => (s.handle ? [{ index }] : []));
    if (this.handles) this.handles.set(handled, () => this.planes, this.keys);
    this.stale = true;
  }

  /**
   * Sets what a layer highlights: caps, drawn in their colour mixed half and half with each cap's
   * own and outlined, and the cuts of single faces, outlined where they meet the caps.
   */
  setHighlights(layer: HighlightLayer, caps: CapHighlight[], cuts: CutHighlight[]): void {
    const now = this.highlights[layer];
    const same = <T extends object>(a: T[], b: T[]) =>
      a.length === b.length &&
      a.every(
        (x, i) =>
          Object.keys(x).every((k) => x[k as keyof T] === b[i][k as keyof T]) &&
          Object.keys(b[i]).length === Object.keys(x).length,
      );
    if (same(now.caps, caps) && same(now.cuts, cuts)) return;
    this.highlights[layer] = { caps, cuts };
    this.hoverDirty = true;
  }

  /**
   * Where a capped section hides what lies behind `point`, a point kept on a face of `model`:
   * how far towards the eye, along the unit vector `toward`, the plane that bounds what is kept
   * is, and that section's index. `null` where no plane is crossed before leaving what is kept, or
   * that plane has no cap.
   */
  capAt(
    model: string,
    point: readonly number[],
    toward: readonly number[],
  ): { index: number; distance: number } | null {
    const p = new Vector3(...point);
    const t = new Vector3(...toward);
    const crossings = this.cutting(model)
      .flatMap((i) => {
        const along = this.planes[i].normal.dot(t);
        if (along >= 0) return [];
        return [{ i, distance: Math.max(0, -this.planes[i].distanceToPoint(p) / along) }];
      })
      .sort((a, b) => a.distance - b.distance);
    for (const { i, distance } of crossings) {
      // Just past the plane, towards the eye: cut away when this plane bounds what is kept.
      const past = p.clone().addScaledVector(t, distance + Math.max(1e-4, distance * 1e-6));
      if (this.keeps(model, past.toArray())) continue;
      return this.list[i].cap === null || this.wireframeColor !== null
        ? null
        : { index: i, distance };
    }
    return null;
  }

  /**
   * The two stencil meshes that count, for each pixel, how many of `body`'s surfaces lie behind
   * the plane of section `index`: odd inside a closed body. With `only`, only that instance counts.
   */
  private stencilPair(
    body: SectionBody,
    index: number,
    order: number,
    only?: number | ReadonlySet<number>,
  ): Mesh[] {
    return (
      [
        [BackSide, IncrementWrapStencilOp],
        [FrontSide, DecrementWrapStencilOp],
      ] as const
    ).map(([side, op]) => {
      const material = new MeshStandardMaterial({
        colorWrite: false,
        depthWrite: false,
        depthTest: false,
        side,
        clippingPlanes: [this.planes[index]],
        stencilWrite: true,
        stencilFunc: AlwaysStencilFunc,
        stencilFail: op,
        stencilZFail: op,
        stencilZPass: op,
      });
      // Only opaque faces count towards caps; faint bodies have no cap.
      useStyleTexture(material, body.styles, this.background, 'cap');
      const mesh = follower(body, material);
      if (mesh instanceof InstancedMesh && body.object instanceof InstancedMesh) {
        const zero = new Matrix4().makeScale(0, 0, 0);
        mesh.instanceMatrix = new InstancedBufferAttribute(
          new Float32Array(body.object.instanceMatrix.array),
          16,
        );
        mesh.userData.syncSectionInstances = () => {
          const source = body.object as InstancedMesh;
          mesh.instanceMatrix.array.set(source.instanceMatrix.array);
          const placements = body.openings?.length ? body.placements() : null;
          body.capVisible().forEach((visible, i) => {
            if (
              !visible ||
              (placements !== null &&
                (!placements[i] || !canCap(body, placements[i], this.list[index].plane))) ||
              (only !== undefined && (typeof only === 'number' ? i !== only : !only.has(i)))
            )
              mesh.setMatrixAt(i, zero);
          });
          mesh.instanceMatrix.needsUpdate = true;
        };
        mesh.userData.syncSectionInstances();
      } else {
        mesh.userData.syncSectionInstances = () => {
          const placement = body.openings?.length ? body.placements()[0] : null;
          mesh.scale.setScalar(
            body.capVisible()[0] &&
              (placement === null ||
                (placement && canCap(body, placement, this.list[index].plane))) &&
              (only === undefined || (typeof only === 'number' ? only === 0 : only.has(0)))
              ? 1
              : 0,
          );
          mesh.updateMatrix();
        };
        mesh.userData.syncSectionInstances();
      }
      mesh.name = 'section stencil';
      mesh.renderOrder = order;
      return mesh;
    });
  }

  /**
   * Makes the highlighted caps: after each section's own cap, for each highlighted instance, a
   * stencil of that instance alone and a copy of the cap drawn where it counts, and the outline of
   * its cut; and the outlines of the highlighted faces' cuts.
   */
  private rebuildHover(bodies: readonly SectionBody[]): void {
    this.hoverDirty = false;
    for (const part of this.hoverParts) {
      part.removeFromParent();
      (part.material as Material).dispose();
    }
    this.hoverParts = [];
    for (const { layer, mesh } of this.hoverOutlines) {
      mesh.removeFromParent();
      layer.dispose();
    }
    this.hoverOutlines = [];
    this.hoverStale = true;
    const outline = (
      cap: Cap,
      body: SectionBody,
      instance: number,
      color: string,
      face?: number,
    ) => {
      const layer = new EdgeLayer();
      const mesh = layer.mesh();
      mesh.name = 'section highlight outline';
      mesh.material.uniforms.color.value.set(color);
      // Cut as the cap is, by the other sections' planes.
      copySectionClip(mesh.material, cap.cap.material as Material);
      mesh.material.depthTest = false;
      mesh.material.transparent = true;
      mesh.renderOrder = 7;
      this.three.add(mesh);
      this.hoverOutlines.push({ index: cap.index, body, instance, face, layer, mesh });
    };
    // The caps that cut a closed body: those of its model.
    const capsOf = (object: Object3D, instance: number) => {
      const body = bodies.find((b) => b.object === object);
      if (!body?.closed) return { body, caps: [] };
      return {
        body,
        caps: this.caps.filter(
          (c) =>
            c.model === body.model &&
            // sectionBodies makes a new wrapper on each draw; the mesh keeps the body's identity.
            (!c.body || c.body.object === body.object) &&
            (!c.instances || c.instances.has(instance)),
        ),
      };
    };
    const layers = [this.highlights.selection, this.highlights.hover];
    for (const { cuts } of layers) {
      for (const cut of cuts) {
        const { body, caps } = capsOf(cut.object, cut.instance);
        for (const cap of caps) if (body) outline(cap, body, cut.instance, cut.color, cut.face);
      }
    }
    // For each cap, the instances it highlights, in drawing order.
    const perCap = new Map<Cap, Array<{ body: SectionBody; instance: number; color: string }>>();
    for (const { caps: highlighted } of layers) {
      for (const target of highlighted) {
        const { body, caps } = capsOf(target.object, target.instance);
        if (!body) continue;
        for (const cap of caps) {
          if (target.section !== undefined && target.section !== cap.index) continue;
          if (cap.instances && !cap.instances.has(target.instance)) continue;
          const list = perCap.get(cap) ?? [];
          list.push({ body, instance: target.instance, color: target.color });
          perCap.set(cap, list);
          outline(cap, body, target.instance, target.color);
        }
      }
    }
    for (const [{ index, cap, gap }, list] of perCap) {
      const material = cap.material as MeshStandardMaterial;
      // Each between this cap and the next cap, which starts `gap` after it.
      const step = (gap * 0.8) / (2 * list.length + 1);
      list.forEach(({ body, instance, color }, k) => {
        const order = cap.renderOrder + step * (2 * k + 1);
        const stencils = this.stencilPair(body, index, order, instance);
        for (const mesh of stencils) mesh.name = 'section highlight stencil';
        const lit = material.clone();
        lit.color.lerp(new Color(color), 0.5);
        // A clone copies the planes; the cap's own move when a section is dragged. The cap's
        // shader, with its hatching and section test, is shared, and so is its program's key.
        lit.clippingPlanes = material.clippingPlanes;
        lit.clipIntersection = material.clipIntersection;
        lit.onBeforeCompile = material.onBeforeCompile;
        lit.customProgramCacheKey = material.customProgramCacheKey;
        const copy = new Mesh(cap.geometry, lit);
        copy.name = 'section highlight cap';
        copy.renderOrder = order + step;
        copy.frustumCulled = false;
        copy.onAfterRender = (renderer) => renderer.clearStencil();
        // A child of the cap, so placed and shown with it.
        cap.add(copy);
        this.hoverParts.push(...stencils, copy);
      });
    }
  }

  /**
   * Draws the rejected portion faintly, without highlights, using the inverse of the surface test.
   * Each instance keeps its own colour; the copy has no cap.
   */
  private ghost(body: SectionBody, clip: SectionClip): void {
    const surface = body.surface.clone();
    useGhostLooks(surface, body.looks);
    Object.assign(surface, {
      side: FrontSide,
      transparent: true,
      opacity: look.faintOpacity,
      depthWrite: false,
    });
    sectionClip(surface, { ...clip, inverse: true });
    const mesh = follower(body, surface);
    mesh.name = 'section ghost';
    this.parts.push(mesh);
    for (const edges of body.edgeMeshes()) {
      const source = edges.material;
      const material = new ShaderMaterial({
        vertexShader: source.vertexShader,
        fragmentShader: source.fragmentShader,
        // The same uniforms as the instance's edges, so they are as wide and coloured, but fainter.
        uniforms: { ...source.uniforms, opacity: { value: look.faintEdges } },
        clipping: true,
        transparent: true,
        depthWrite: false,
      });
      sectionClip(material, { ...clip, inverse: true });
      const line = new Mesh(edges.geometry, material);
      line.name = 'section ghost edges';
      line.frustumCulled = false;
      line.renderOrder = 2;
      edges.add(line);
      this.parts.push(line);
    }
  }

  /** Marks the caps and planes to be placed again before the next draw: after a body moves. */
  moved(): void {
    this.stale = true;
  }

  /** Places each cap and drawn plane on its plane, over the bodies it cuts. */
  private place(bodies: Iterable<SectionBody>): void {
    if (!this.stale) return;
    this.stale = false;
    const handled = this.handles?.indices ?? [];
    if (
      this.quads.length === 0 &&
      this.stencils.length === 0 &&
      this.outlines.length === 0 &&
      this.hoverOutlines.length === 0 &&
      handled.length === 0
    ) {
      return;
    }
    const all = [...bodies];
    const box = new Box3();
    // A body the plane does not pass through needs no cap there: all of it is kept, or all cut
    // away. Its stencil draws are skipped, which on many bodies is most of a cap's cost.
    const boxes = new Map<Object3D, Box3>();
    const boundsOf = (body: SectionBody) => {
      let bounds = boxes.get(body.object);
      if (!bounds) {
        bounds = body.bounds();
        boxes.set(body.object, bounds);
      }
      return bounds;
    };
    for (const { mesh, body, index } of this.stencils) {
      const bounds = boundsOf(body);
      mesh.visible = !bounds.isEmpty() && this.planes[index].intersectsBox(bounds);
    }
    // Cutting is deferred until prepare (normally the next animation frame), not pointermove.
    // Outlines and the 192-square plane field share the same cuts, including in wireframe.
    const cuts = new Map<number, Array<{ model: string; segments: Segments; fill: boolean }>>();
    const needed = new Set([...this.drawnPlanes.keys(), ...this.outlines.map((o) => o.index)]);
    for (const index of needed) {
      const plane = this.planes[index];
      const groups: Array<{ model: string; segments: Segments; fill: boolean }> = [];
      for (const body of all) {
        if (!applies(this.list[index], body.model) || !body.object.visible) continue;
        const bounds = boundsOf(body);
        if (bounds.isEmpty() || !plane.intersectsBox(bounds)) continue;
        const geometry = body.geometry;
        const triangles = {
          positions: geometry.getAttribute('position').array,
          index: geometry.getIndex()?.array ?? [],
          faceIndex: geometry.getAttribute('faceIndex')?.array,
        };
        const styles = body.styles();
        body.placements().forEach((matrix, i) => {
          const segments: Segments = { starts: [], ends: [] };
          cut(triangles, matrix, plane, segments, (face) => styles.sectionOutlineShown(i, face));
          if (segments.starts.length)
            groups.push({
              model: body.model,
              segments,
              fill: canCap(body, matrix, this.list[index].plane),
            });
        });
      }
      cuts.set(index, groups);
    }
    for (const { index, model, layer } of this.outlines) {
      const groups = (cuts.get(index) ?? []).filter((g) => g.model === model);
      layer.setSegments(
        new Float32Array(groups.flatMap((g) => g.segments.starts)),
        new Float32Array(groups.flatMap((g) => g.segments.ends)),
      );
    }
    this.cutHoverOutlines();
    for (const { index, meshes } of this.quads) {
      const section = this.list[index];
      box.makeEmpty();
      for (const body of all) {
        if (applies(section, body.model) && body.object.visible) box.union(boundsOf(body));
      }
      if (box.isEmpty()) {
        for (const mesh of meshes) mesh.visible = false;
        continue;
      }
      const plane = this.planes[index];
      const centre = box.getCenter(new Vector3());
      plane.projectPoint(centre, centre);
      const diagonal = box.getSize(new Vector3()).length();
      const size = diagonal * 1.2;
      const turn = new Quaternion().setFromUnitVectors(new Vector3(0, 0, 1), plane.normal);
      for (const mesh of meshes) {
        mesh.visible = true;
        mesh.position.copy(centre);
        mesh.quaternion.copy(turn);
        mesh.scale.set(size, size, 1);
      }
      const drawn = this.drawnPlanes.get(index);
      if (drawn) {
        const inverse = turn.clone().invert();
        const a = new Vector3(),
          b = new Vector3();
        const projected: PlaneCut[] = (cuts.get(index) ?? []).map(({ segments, fill }) => {
          const local: PlaneCut = { segments: [], fill };
          for (let i = 0; i < segments.starts.length; i += 3) {
            a.fromArray(segments.starts, i).sub(centre).applyQuaternion(inverse);
            b.fromArray(segments.ends, i).sub(centre).applyQuaternion(inverse);
            local.segments.push([a.x, a.y, b.x, b.y]);
          }
          return local;
        });
        const field = sectionField(projected, Math.max(diagonal * 0.2, 1e-6));
        drawn.visible = field !== null;
        if (field) {
          const texture = drawn.material.field.sectionDistance.value;
          // Keep the same GL texture between drag frames.
          texture.image = { data: field.data, width: field.resolution, height: field.resolution };
          texture.needsUpdate = true;
          drawn.position.copy(
            a
              .set(field.min[0] + field.size / 2, field.min[1] + field.size / 2, 0)
              .applyQuaternion(turn)
              .add(centre),
          );
          drawn.scale.set(field.size, field.size, 1);
        }
      }
    }
    // Handle pivots start at the shown box centre, then follow the recorded cause of a change.
    for (const index of handled) {
      box.makeEmpty();
      for (const body of all) {
        if (body.object.visible) box.union(boundsOf(body));
      }
      if (box.isEmpty()) continue;
      const plane = this.planes[index];
      const key = this.keys[index];
      let pivot = this.pivots.get(key);
      const before = this.boxes.get(key);
      if (!pivot || (before && !before.equals(box) && !box.containsPoint(pivot))) {
        pivot = plane.projectPoint(box.getCenter(new Vector3()), new Vector3());
        this.pivots.set(key, pivot);
      }
      this.boxes.set(key, box.clone());
      this.handles?.place(index, pivot, plane);
    }
  }

  /** Cuts the highlight outlines along their planes, from the bodies as they are placed now. */
  private cutHoverOutlines(): void {
    this.hoverStale = false;
    for (const { index, body, instance, face: only, layer } of this.hoverOutlines) {
      const out: Segments = { starts: [], ends: [] };
      const matrix = body.placements()[instance];
      if (matrix && canCap(body, matrix, this.list[index].plane)) {
        const geometry = body.geometry;
        const styles = body.styles();
        cut(
          {
            positions: geometry.getAttribute('position').array,
            index:
              (only === undefined ? undefined : faceTriangles(geometry, only)) ??
              geometry.getIndex()?.array ??
              [],
            faceIndex: geometry.getAttribute('faceIndex')?.array,
          },
          matrix,
          this.planes[index],
          out,
          (face) => (only === undefined || face === only) && styles.drawn(instance, face),
        );
      }
      layer.setSegments(new Float32Array(out.starts), new Float32Array(out.ends));
    }
  }

  /** Opaque caps and the stencil surfaces that limit them to closed bodies. */
  idOccluders(): Mesh[] {
    return this.parts.filter(
      (part): part is Mesh =>
        part instanceof Mesh &&
        part.visible &&
        (part.name === 'section stencil' || part.name === 'section cap'),
    );
  }

  /** The outline meshes, with their widths in CSS pixels: the scene sets their resolution. */
  outlineMeshes(): Array<{ mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>; width: number }> {
    return [
      ...this.outlines.map(({ index, mesh }) => ({
        mesh,
        width: this.list[index].outline?.width ?? 1,
      })),
      ...this.hoverOutlines.map(({ mesh }) => ({ mesh, width: look.highlightWidth })),
    ];
  }

  private add(object: Object3D): void {
    this.parts.push(object);
    this.three.add(object);
  }
}

/**
 * Makes a ghost's material draw each instance in its own colour, and not at all when it is hidden:
 * no face's colour, opacity or sides, so highlights do not show in the ghost. The looks are read
 * again before each draw, and the texture written when they change.
 */
function useGhostLooks(
  material: MeshStandardMaterial,
  looks: () => Array<{ color: string; shown: boolean }>,
): void {
  const map = { value: new DataTexture(new Float32Array(4), 1, 1, RGBAFormat, FloatType) };
  let written = '';
  const write = () => {
    const all = looks();
    const key = JSON.stringify(all);
    if (key === written) return;
    written = key;
    const data = new Float32Array(Math.max(all.length, 1) * 4);
    all.forEach(({ color, shown }, i) => {
      const n = color ? Number.parseInt(color.slice(1), 16) : -1;
      data.set(
        n < 0
          ? [-1, 0, 0, Number(shown)]
          : [(n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255, Number(shown)],
        i * 4,
      );
    });
    map.value.dispose();
    map.value = new DataTexture(data, 1, Math.max(all.length, 1), RGBAFormat, FloatType);
    map.value.needsUpdate = true;
  };
  write();
  material.customProgramCacheKey = () => 'section ghost';
  material.onBeforeCompile = (shader) => {
    shader.uniforms.ghostMap = map;
    shader.vertexShader = shader.vertexShader
      .replace(
        '#include <common>',
        '#include <common>\nuniform sampler2D ghostMap;\nflat out vec4 vGhost;',
      )
      .replace(
        '#include <begin_vertex>',
        `#include <begin_vertex>
#ifdef USE_INSTANCING
int ghostRow = gl_InstanceID;
#else
int ghostRow = 0;
#endif
vGhost = texelFetch(ghostMap, ivec2(0, ghostRow), 0);`,
      );
    shader.fragmentShader = shader.fragmentShader
      .replace('#include <common>', '#include <common>\nflat in vec4 vGhost;')
      .replace(
        '#include <color_fragment>',
        `#include <color_fragment>
if (vGhost.a < 0.5) discard;
if (vGhost.r >= 0.0) diffuseColor.rgb = vGhost.rgb;`,
      );
  };
  material.onBeforeRender = write;
  const dispose = material.dispose.bind(material);
  material.dispose = () => {
    map.value.dispose();
    dispose();
  };
}

function applies(section: SectionDraw, model: string): boolean {
  return section.models === null || section.models.includes(model);
}

/**
 * A mesh that draws a body's geometry with another material, as a child of the body's mesh, so it
 * is placed and shown as the body is. Instances share the body's instance matrices. The body's mesh
 * is made again when its instance count changes, and the sections with it.
 */
function follower(body: SectionBody, material: Material): Mesh {
  const source = body.object;
  const mesh =
    source instanceof InstancedMesh
      ? new InstancedMesh(source.geometry, material, source.count)
      : new Mesh(source.geometry, material);
  if (mesh instanceof InstancedMesh && source instanceof InstancedMesh) {
    mesh.instanceMatrix = source.instanceMatrix;
  }
  mesh.frustumCulled = false;
  source.add(mesh);
  return mesh;
}
