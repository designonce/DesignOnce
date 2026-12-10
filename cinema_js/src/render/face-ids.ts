// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { BufferGeometry, Mesh } from 'three';
import {
  type Camera,
  Color,
  DoubleSide,
  GLSL3,
  InstancedMesh,
  type Matrix4,
  MeshBasicMaterial,
  OrthographicCamera,
  PerspectiveCamera,
  type Plane,
  Scene,
  ShaderMaterial,
  type WebGLRenderer,
  WebGLRenderTarget,
} from 'three';
import type { Rect, ScreenBox } from './pick.ts';
import {
  STYLE_FACE_TEST,
  STYLE_FRAGMENT_PARS,
  STYLE_VERTEX,
  STYLE_VERTEX_PARS,
  type StyleTexture,
  stylePassDefine,
} from './style-texture.ts';

/** One body's faces and their placed instances. The base is the first id before this body. */
export type IdDraw = {
  geometry: BufferGeometry;
  matrices: readonly Matrix4[];
  styles: StyleTexture;
  planes: readonly Plane[];
  clipIntersection: boolean;
  faceCount: number;
  base: number;
  model: string;
  body: string;
  faceIds: readonly (string | undefined)[];
};

/** A body's ID material and mesh, kept between reads so the shader program is compiled once. */
type IdEntry = { material: ShaderMaterial; mesh: InstancedMesh; capacity: number };

// The body's first id and face count are uniforms, so every body uses the same program.
const ID_VERTEX = `#include <clipping_planes_pars_vertex>
${STYLE_VERTEX_PARS}
uniform uint idBase;
uniform uint idFaceCount;
flat out uint vId;
void main() {
  ${STYLE_VERTEX}
  uint instanceId = 0u;
  vec4 placed = vec4(position, 1.0);
#ifdef USE_INSTANCING
  instanceId = uint(gl_InstanceID);
  placed = instanceMatrix * placed;
#endif
  vId = idBase + 1u + instanceId * idFaceCount + uint(faceIndex + 0.5);
  vec4 mvPosition = modelViewMatrix * placed;
  gl_Position = projectionMatrix * mvPosition;
  #include <clipping_planes_vertex>
}`;

const ID_FRAGMENT = `#include <clipping_planes_pars_fragment>
${STYLE_FRAGMENT_PARS}
flat in uint vId;
out vec4 outColor;
void main() {
  #include <clipping_planes_fragment>
  ${STYLE_FACE_TEST}
  outColor = vec4(float(vId & 255u), float((vId >> 8u) & 255u),
                  float((vId >> 16u) & 255u), float((vId >> 24u) & 255u)) / 255.0;
}`;

/**
 * Reads the visible face ids in a cropped view of the selection box. A box drag reads once a
 * frame, so the pass keeps each body's material and mesh, the section caps' materials and its
 * render target between reads, and frees a body's when the body is no longer drawn.
 */
export class FaceIdPass {
  private target?: WebGLRenderTarget;
  private readonly renderer: WebGLRenderer;
  private readonly entries = new Map<BufferGeometry, IdEntry>();
  private readonly caps = new Map<Mesh, MeshBasicMaterial>();
  constructor(renderer: WebGLRenderer) {
    this.renderer = renderer;
  }

  read(
    draws: readonly IdDraw[],
    camera: Camera,
    box: ScreenBox,
    rect: Rect,
    dpr: number,
    occluders: readonly Mesh[] = [],
  ): Uint32Array {
    const left = Math.max(0, Math.floor(box.left * dpr));
    const top = Math.max(0, Math.floor(box.top * dpr));
    const right = Math.min(Math.ceil(rect.width * dpr), Math.ceil(box.right * dpr));
    const bottom = Math.min(Math.ceil(rect.height * dpr), Math.ceil(box.bottom * dpr));
    const width = right - left,
      height = bottom - top;
    if (width <= 0 || height <= 0) return new Uint32Array();
    // The target grows to the largest box read and is drawn in its lower left corner, so a box
    // that changes size each frame does not make a new target each frame.
    if (!this.target)
      this.target = new WebGLRenderTarget(width, height, {
        depthBuffer: true,
        stencilBuffer: true,
      });
    else if (width > this.target.width || height > this.target.height)
      this.target.setSize(Math.max(width, this.target.width), Math.max(height, this.target.height));
    this.target.viewport.set(0, 0, width, height);
    this.target.scissor.set(0, 0, width, height);
    this.target.scissorTest = true;
    const originalTarget = this.renderer.getRenderTarget();
    const clear = this.renderer.getClearColor(new Color()).clone();
    const alpha = this.renderer.getClearAlpha();
    const originalOffset =
      camera instanceof PerspectiveCamera && camera.view ? { ...camera.view } : undefined;
    const bounds =
      camera instanceof OrthographicCamera
        ? { left: camera.left, right: camera.right, top: camera.top, bottom: camera.bottom }
        : undefined;
    const scene = new Scene();
    try {
      if (camera instanceof PerspectiveCamera) {
        const view = originalOffset;
        if (view?.enabled) {
          camera.setViewOffset(
            view.fullWidth,
            view.fullHeight,
            view.offsetX + (left * view.width) / (rect.width * dpr),
            view.offsetY + (top * view.height) / (rect.height * dpr),
            (width * view.width) / (rect.width * dpr),
            (height * view.height) / (rect.height * dpr),
          );
        } else camera.setViewOffset(rect.width * dpr, rect.height * dpr, left, top, width, height);
      } else if (camera instanceof OrthographicCamera && bounds) {
        const dx = (bounds.right - bounds.left) / (rect.width * dpr);
        const dy = (bounds.top - bounds.bottom) / (rect.height * dpr);
        camera.left = bounds.left + left * dx;
        camera.right = bounds.left + right * dx;
        camera.top = bounds.top - top * dy;
        camera.bottom = bounds.top - bottom * dy;
        camera.updateProjectionMatrix();
      }
      const drawn = new Set<BufferGeometry>();
      for (const draw of draws) {
        if (!draw.faceCount || !draw.matrices.length) continue;
        drawn.add(draw.geometry);
        const entry = this.entry(draw);
        const { material, mesh } = entry;
        material.uniforms.styleMap.value = draw.styles.texture;
        material.uniforms.idBase.value = draw.base;
        material.uniforms.idFaceCount.value = draw.faceCount;
        material.clippingPlanes = [...draw.planes];
        material.clipIntersection = draw.clipIntersection;
        mesh.count = draw.matrices.length;
        draw.matrices.forEach((matrix, i) => {
          mesh.setMatrixAt(i, matrix);
        });
        mesh.instanceMatrix.needsUpdate = true;
        scene.add(mesh);
      }
      for (const [geometry, entry] of this.entries)
        if (!drawn.has(geometry)) {
          this.free(entry);
          this.entries.delete(geometry);
        }
      const capped = new Set<Mesh>();
      for (const source of occluders) {
        source.updateWorldMatrix(true, false);
        const copy = source.clone();
        copy.matrixAutoUpdate = false;
        copy.matrix.copy(source.matrixWorld);
        // A copy shares its source's instance buffers, so it has none of its own to free. It is
        // never disposed: disposing an instanced mesh frees its instance buffers on the GPU,
        // which here are the source's.
        if (source instanceof InstancedMesh && copy instanceof InstancedMesh) {
          const share = () => {
            copy.instanceMatrix = source.instanceMatrix;
            copy.instanceColor = source.instanceColor;
            copy.morphTexture = source.morphTexture;
          };
          share();
          copy.onBeforeRender = (...args) => {
            source.onBeforeRender(...args);
            share();
          };
        }
        if (source.name === 'section cap') {
          capped.add(source);
          copy.material = this.capMaterial(source);
          copy.onAfterRender = (renderer) => renderer.clearStencil();
        }
        scene.add(copy);
      }
      for (const [source, material] of this.caps)
        if (!capped.has(source)) {
          material.dispose();
          this.caps.delete(source);
        }
      this.renderer.setRenderTarget(this.target);
      this.renderer.setClearColor(0x000000, 0);
      this.renderer.clear(true, true, true);
      this.renderer.render(scene, camera);
      const pixels = new Uint8Array(width * height * 4);
      this.renderer.readRenderTargetPixels(this.target, 0, 0, width, height, pixels);
      const found = new Set<number>();
      for (let i = 0; i < pixels.length; i += 4) {
        const id =
          (pixels[i] | (pixels[i + 1] << 8) | (pixels[i + 2] << 16) | (pixels[i + 3] << 24)) >>> 0;
        if (id) found.add(id);
      }
      return Uint32Array.from(found);
    } finally {
      if (camera instanceof PerspectiveCamera) {
        if (originalOffset) {
          camera.setViewOffset(
            originalOffset.fullWidth,
            originalOffset.fullHeight,
            originalOffset.offsetX,
            originalOffset.offsetY,
            originalOffset.width,
            originalOffset.height,
          );
          if (!originalOffset.enabled && camera.view) {
            camera.view.enabled = false;
            camera.updateProjectionMatrix();
          }
        } else camera.clearViewOffset();
      } else if (camera instanceof OrthographicCamera && bounds) {
        Object.assign(camera, bounds);
        camera.updateProjectionMatrix();
      }
      // The kept meshes leave the scene so it holds no reference to them.
      scene.clear();
      this.renderer.setRenderTarget(originalTarget);
      this.renderer.setClearColor(clear, alpha);
    }
  }

  /** The body's kept material and mesh, made again when it has more instances than before. */
  private entry(draw: IdDraw): IdEntry {
    const existing = this.entries.get(draw.geometry);
    if (existing && existing.capacity >= draw.matrices.length) return existing;
    if (existing) existing.mesh.dispose();
    const material =
      existing?.material ??
      new ShaderMaterial({
        glslVersion: GLSL3,
        side: DoubleSide,
        clipping: true,
        uniforms: {
          styleMap: { value: null },
          idBase: { value: 0 },
          idFaceCount: { value: 0 },
        },
        // The all pass excludes hidden faces and preserves both sides for depth occlusion.
        defines: { STYLE_PASS: stylePassDefine('all') },
        vertexShader: ID_VERTEX,
        fragmentShader: ID_FRAGMENT,
      });
    const mesh = new InstancedMesh(draw.geometry, material, draw.matrices.length);
    mesh.frustumCulled = false;
    const entry = { material, mesh, capacity: draw.matrices.length };
    this.entries.set(draw.geometry, entry);
    return entry;
  }

  /** A section cap's stencil material for the ID pass: it writes no colour, only the stencil. */
  private capMaterial(source: Mesh): MeshBasicMaterial {
    let material = this.caps.get(source);
    if (!material) {
      material = new MeshBasicMaterial({ color: 0, opacity: 0, transparent: false });
      this.caps.set(source, material);
    }
    const original = source.material as MeshBasicMaterial;
    material.side = original.side;
    material.clippingPlanes = original.clippingPlanes;
    material.stencilWrite = original.stencilWrite;
    material.stencilRef = original.stencilRef;
    material.stencilFunc = original.stencilFunc;
    material.stencilFail = original.stencilFail;
    material.stencilZFail = original.stencilZFail;
    material.stencilZPass = original.stencilZPass;
    return material;
  }

  /** Frees a body's mesh and material; the body's geometry belongs to the scene and stays. */
  private free(entry: IdEntry): void {
    entry.mesh.dispose();
    entry.material.dispose();
  }

  dispose(): void {
    for (const entry of this.entries.values()) this.free(entry);
    this.entries.clear();
    for (const material of this.caps.values()) material.dispose();
    this.caps.clear();
    this.target?.dispose();
    this.target = undefined;
  }
}
