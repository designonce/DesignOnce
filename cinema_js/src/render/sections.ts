// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Section planes in Three.js. Each body's material, and its instances' edge materials,
// take the planes that apply to its model (Three.js's clipping planes for each material). A section
// with a cap colour fills where it cuts a closed body, by the stencil method: the cut bodies' back
// faces add one to the stencil and their front faces take one away, both clipped by that plane
// only; then a quad on the plane draws where the stencil is not zero, clipped by the other planes,
// and the stencil is cleared for the next section. Only bodies checked to be closed get a cap.
// A section can also draw its plane, faintly. A `sliceOnly` section hides the surfaces and edges of
// the models it cuts (their materials are not drawn), but its stencil meshes still count them, so
// its caps show alone.
//
// `union` sections that cut a body keep what any of them keeps (Three.js's `clipIntersection`), so
// together they remove only what is below all of them. The cap of each is then drawn only where it
// is below the other union planes, the part of its plane that bounds what is kept. A `ghost` draws
// what the planes cut away faintly: the body again, and its edges, cut by the planes turned round.

import {
  AlwaysStencilFunc,
  BackSide,
  Box3,
  type BufferGeometry,
  Color,
  DataTexture,
  DecrementWrapStencilOp,
  DoubleSide,
  FloatType,
  FrontSide,
  IncrementWrapStencilOp,
  InstancedBufferAttribute,
  type InstancedBufferGeometry,
  InstancedMesh,
  type Material,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  NotEqualStencilFunc,
  type Object3D,
  Plane,
  PlaneGeometry,
  Quaternion,
  ReplaceStencilOp,
  RGBAFormat,
  ShaderMaterial,
  type Scene as ThreeScene,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { look } from '../core/look.ts';
import { EdgeLayer } from './edges.ts';
import type { SectionHandles } from './section-handles.ts';
import { cut, type Segments } from './section-outline.ts';
import { type StyleTexture, useStyleTexture } from './style-texture.ts';

/** A section as the drawing layer takes it. */
export type SectionDraw = {
  /** `[nx, ny, nz, d]`, the normal of unit length: it keeps the points where `n·p >= d`. */
  plane: readonly number[];
  /** The models it cuts; `null` for every model. */
  models: readonly string[] | null;
  /** The cap colour, `#rrggbb`; `null` for no cap. */
  cap: string | null;
  /** Whether the edges stay whole; otherwise the plane cuts them too. */
  keepEdges: boolean;
  /** Whether the plane is drawn. */
  show: boolean;
  /** The line round each cut, `#rrggbb` and a width in CSS pixels; `null` for none. */
  outline: { color: string; width: number } | null;
  /** A drag handle that moves the plane along its normal. */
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

/** The colour of a drawn plane. */
export const PLANE_COLOR = '#3d7fd9';

/** What the sections need of a body. */
export type SectionBody = {
  model: string;
  object: Mesh | InstancedMesh;
  /** Every material the body's surface draws with. */
  materials: () => Material[];
  styles: () => StyleTexture;
  closed: boolean;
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

/** The order of a section's draws: after the opaque bodies (0), before the edges (1). */
const ORDER = 0.1;

export class Sections {
  private list: SectionDraw[] = [];
  private planes: Plane[] = [];
  /** Each plane turned round: it keeps what the plane cuts away. */
  private flipped: Plane[] = [];
  /** The stencil meshes, caps and drawn planes of the sections, made again when they change. */
  private parts: Object3D[] = [];
  /** For each section, its cap and drawn plane, placed by `place`. */
  private quads: Array<{ index: number; meshes: Mesh[] }> = [];
  /** The stencil meshes, each with its body and section: drawn only where the plane cuts the body. */
  private stencils: Array<{ mesh: Mesh; body: SectionBody; index: number }> = [];
  /** The outline of each section that has one: cut again whenever the section is placed. */
  private outlines: Array<{
    index: number;
    layer: EdgeLayer;
    mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>;
  }> = [];
  private stale = true;
  /** Whether the bodies' planes and the caps must be made again before the next draw. */
  private dirty = false;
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

  /**
   * Whether `point` (world) of a body of `model` is kept: by every section that cuts it, or by any
   * when they are all union sections.
   */
  keeps(model: string, point: readonly number[]): boolean {
    const p = new Vector3(...point);
    const kept = this.cutting(model).map((i) => this.planes[i].distanceToPoint(p) >= -1e-6);
    return this.unites(model) ? kept.some(Boolean) : kept.every(Boolean);
  }

  /** The indices of the sections that cut the bodies of `model`. */
  private cutting(model: string): number[] {
    return this.list.flatMap((s, i) => (applies(s, model) ? [i] : []));
  }

  /** Whether the sections that cut `model` are all union sections, so they keep what any keeps. */
  unites(model: string): boolean {
    const cutting = this.cutting(model);
    return cutting.length > 0 && cutting.every((i) => this.list[i].union === true);
  }

  /** Whether a section hides the bodies of `model`, so that only its slice shows. */
  hides(model: string): boolean {
    return this.list.some((s) => s.sliceOnly && applies(s, model));
  }

  set(list: readonly SectionDraw[]): void {
    // Only planes moved, as while a section is dragged: every material holds the same Plane
    // objects, so they change in place, and the caps and outlines are placed and cut again,
    // without making their meshes again.
    const shape = (all: readonly SectionDraw[]) =>
      JSON.stringify(all.map((s) => ({ ...s, plane: null })));
    if (list.length > 0 && list.length === this.list.length && shape(list) === shape(this.list)) {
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
  edgeClip(model: string): { planes: Plane[]; union: boolean } {
    if (this.global) return { planes: [], union: false };
    const cutting = this.cutting(model);
    if (this.unites(model)) {
      const whole = cutting.some((i) => this.list[i].keepEdges);
      return { planes: whole ? [] : cutting.map((i) => this.planes[i]), union: true };
    }
    return {
      planes: cutting.filter((i) => !this.list[i].keepEdges).map((i) => this.planes[i]),
      union: false,
    };
  }

  /** Before a draw: makes the planes and caps again if they changed, and places the caps. */
  prepare(bodies: () => Iterable<SectionBody>): void {
    // Stale: a plane or a body moved. The stencil meshes, caps, drawn planes and outlines are all
    // placed again; a section with only an outline has no quad, and its outline must still move.
    if (!this.dirty && !this.stale) return;
    const all = [...bodies()];
    if (this.dirty) this.rebuild(all);
    this.place(all);
  }

  /** Frees the sections' meshes, outlines and handles. */
  dispose(): void {
    this.list = [];
    this.planes = [];
    this.flipped = [];
    this.rebuild([]);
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
    this.stencils = [];
    for (const { layer } of this.outlines) layer.dispose();
    this.outlines = [];
    const all = [...bodies];
    for (const body of all) {
      const cut = this.global ? [] : this.cutting(body.model);
      const union = this.unites(body.model);
      const shown = !this.hides(body.model);
      for (const material of body.materials()) {
        material.clippingPlanes = cut.map((i) => this.planes[i]);
        material.clipIntersection = union;
        material.visible = shown;
      }
      const edges = this.edgeClip(body.model);
      for (const material of body.edgeMaterials()) {
        material.clippingPlanes = edges.planes;
        material.clipIntersection = edges.union;
        material.visible = shown;
      }
      if (shown && cut.some((i) => this.list[i].ghost)) this.ghost(body, cut, union);
    }
    // The other sections that cut everything a section cuts also cut its cap and its outline. Of
    // union sections, the others keep the cap only where they cut away: where it bounds what is kept.
    const othersOf = (index: number) =>
      this.list.flatMap((s, i) =>
        i !== index && covers(s, this.list[index])
          ? [s.union && this.list[index].union ? this.flipped[i] : this.planes[i]]
          : [],
      );
    this.list.forEach((section, index) => {
      const meshes: Mesh[] = [];
      if (section.outline) {
        const layer = new EdgeLayer();
        const mesh = layer.mesh();
        mesh.name = 'section outline';
        mesh.material.uniforms.color.value.set(section.outline.color);
        // Its own plane does not cut it: the outline lies on that plane.
        mesh.material.clippingPlanes = othersOf(index);
        mesh.renderOrder = 1;
        this.outlines.push({ index, layer, mesh });
        this.add(mesh);
      }
      const order = ORDER + index * 0.01;
      const closed = all.filter((b) => b.closed && applies(section, b.model));
      if (section.cap !== null && closed.length > 0) {
        for (const body of closed) {
          for (const [side, op] of [
            [BackSide, IncrementWrapStencilOp],
            [FrontSide, DecrementWrapStencilOp],
          ] as const) {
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
              mesh.onBeforeRender = () => {
                const source = body.object as InstancedMesh;
                mesh.instanceMatrix.array.set(source.instanceMatrix.array);
                body.capVisible().forEach((visible, i) => {
                  if (!visible) mesh.setMatrixAt(i, zero);
                });
                mesh.instanceMatrix.needsUpdate = true;
              };
            } else {
              mesh.onBeforeRender = () => mesh.scale.setScalar(body.capVisible()[0] ? 1 : 0);
            }
            mesh.name = 'section stencil';
            mesh.renderOrder = order;
            this.parts.push(mesh);
            this.stencils.push({ mesh, body, index });
          }
        }
        const others = othersOf(index);
        const cap = new Mesh(
          new PlaneGeometry(1, 1),
          new MeshStandardMaterial({
            color: new Color(section.cap),
            metalness: section.capMetalness ?? 0.16,
            roughness: section.capRoughness ?? 0.7,
            side: DoubleSide,
            clippingPlanes: others,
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
        cap.name = 'section cap';
        // A single non-instanced solid can carry its identity through the cap depth pass.
        if (closed.length === 1 && !(closed[0].object instanceof InstancedMesh)) {
          cap.userData.thicknessBody = closed[0].object;
        }
        cap.renderOrder = order + 0.005;
        // Pixels the other planes clip keep their count, so the next section starts from zero.
        cap.onAfterRender = (renderer) => renderer.clearStencil();
        cap.frustumCulled = false;
        meshes.push(cap);
        this.add(cap);
      }
      if (section.show) {
        const plane = new Mesh(
          new PlaneGeometry(1, 1),
          new MeshBasicMaterial({
            color: new Color(PLANE_COLOR),
            transparent: true,
            opacity: 0.12,
            depthWrite: false,
            side: DoubleSide,
          }),
        );
        plane.name = 'section plane';
        plane.renderOrder = 4;
        plane.frustumCulled = false;
        meshes.push(plane);
        this.add(plane);
      }
      if (meshes.length) this.quads.push({ index, meshes });
    });
    const handled = this.list.flatMap((s, i) => (s.handle ? [i] : []));
    if (this.handles && JSON.stringify(handled) !== JSON.stringify(this.handles.indices)) {
      this.handles.set(handled, () => this.planes);
    }
    this.stale = true;
  }

  /**
   * Draws what the sections `cut` (indices) cut away from `body` faintly, without highlights: a copy
   * of its surface in each instance's own colour and of each instance's edges, cut by the planes
   * turned round. Union sections cut away only what is
   * below all of them, so the copy keeps what every turned plane keeps; other sections cut away
   * what is below any, so it keeps what any turned plane keeps.
   */
  private ghost(body: SectionBody, cut: number[], union: boolean): void {
    const planes = cut.map((i) => this.flipped[i]);
    const surface = body.surface.clone();
    useGhostLooks(surface, body.looks);
    Object.assign(surface, {
      side: FrontSide,
      transparent: true,
      opacity: look.faintOpacity,
      depthWrite: false,
      clippingPlanes: planes,
      clipIntersection: !union,
    });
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
        clippingPlanes: planes,
        clipIntersection: !union,
      });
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
    for (const { index, layer } of this.outlines) {
      const plane = this.planes[index];
      const out: Segments = { starts: [], ends: [] };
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
          cut(triangles, matrix, plane, out, (face) => styles.drawn(i, face));
        });
      }
      layer.setSegments(new Float32Array(out.starts), new Float32Array(out.ends));
    }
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
      const size = box.getSize(new Vector3()).length() * 1.2;
      const turn = new Quaternion().setFromUnitVectors(new Vector3(0, 0, 1), plane.normal);
      for (const mesh of meshes) {
        mesh.visible = true;
        mesh.position.copy(centre);
        mesh.quaternion.copy(turn);
        mesh.scale.set(size, size, 1);
      }
    }
    // Each handle in the middle of what its section cuts, on the plane.
    for (const index of handled) {
      const section = this.list[index];
      box.makeEmpty();
      for (const body of all) {
        if (applies(section, body.model) && body.object.visible) box.union(boundsOf(body));
      }
      if (box.isEmpty()) continue;
      const plane = this.planes[index];
      const centre = plane.projectPoint(box.getCenter(new Vector3()), new Vector3());
      this.handles?.place(index, centre, plane);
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
    return this.outlines.map(({ index, mesh }) => ({
      mesh,
      width: this.list[index].outline?.width ?? 1,
    }));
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

/** Whether `outer` cuts every model that `inner` cuts. */
function covers(outer: SectionDraw, inner: SectionDraw): boolean {
  if (outer.models === null) return true;
  return inner.models?.every((m) => outer.models?.includes(m)) ?? false;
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
