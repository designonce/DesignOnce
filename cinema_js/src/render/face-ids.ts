// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { BufferGeometry, Material, Mesh } from 'three';
import {
  type Camera,
  Color,
  DepthStencilFormat,
  DepthTexture,
  DoubleSide,
  GLSL3,
  InstancedMesh,
  Matrix4,
  MeshBasicMaterial,
  NearestFilter,
  type Plane,
  Scene,
  ShaderMaterial,
  UnsignedInt248Type,
  Vector4,
  type WebGLRenderer,
  WebGLRenderTarget,
} from 'three';
import type { GpuLimits } from './gpu-context.ts';
import type { Rect, ScreenBox } from './pick.ts';
import { copySectionClip } from './section-clip.ts';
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
  material?: Material;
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
  // The all pass still counts opaque and see-through faces, but only their drawn sides.
  if (vSide < 0.5 && !gl_FrontFacing) discard;
  if (vSide > 0.5 && vSide < 1.5 && gl_FrontFacing) discard;
  outColor = vec4(float(vId & 255u), float((vId >> 8u) & 255u),
                  float((vId >> 16u) & 255u), float((vId >> 24u) & 255u)) / 255.0;
}`;

/** Reuses a full-view face ID target when it fits; otherwise draws bounded box tiles. */
export class FaceIdPass {
  private target?: WebGLRenderTarget;
  private cached?: { numbers: number[]; objects: object[] };
  /**
   * Whether the target's framebuffer was found complete since it was made or resized. Checking
   * waits for the GPU to finish all earlier work, so it is done once, not on every draw.
   */
  private targetChecked = false;

  begin(): void {
    this.end();
  }

  end(): void {
    this.invalidate();
    this.target?.dispose();
    this.target = undefined;
  }
  /** Contour shutdown also frees kept meshes and section-cap materials; selection keeps its cache. */
  release(): void {
    this.end();
    for (const entry of this.entries.values()) this.free(entry);
    this.entries.clear();
    for (const material of this.caps.values()) material.dispose();
    this.caps.clear();
  }
  private readonly renderer: WebGLRenderer;
  /** The context's limits as last read, which a lost context cannot give. */
  private readonly limits: () => GpuLimits;
  private readonly withDepth: boolean;
  private readonly entries = new Map<BufferGeometry, IdEntry>();
  private readonly caps = new Map<Mesh, MeshBasicMaterial>();
  constructor(renderer: WebGLRenderer, limits: () => GpuLimits, withDepth = false) {
    this.renderer = renderer;
    this.limits = limits;
    this.withDepth = withDepth;
  }

  /**
   * Full-view GPU textures for contours. No readback; only rendered when contours are visible.
   * None while the context is lost.
   */
  contourTextures(
    draws: readonly IdDraw[],
    camera: Camera,
    width: number,
    height: number,
    occluders: readonly Mesh[] = [],
  ): { ids: WebGLRenderTarget['texture']; depth: DepthTexture } | undefined {
    if (this.renderer.getContext().isContextLost()) return undefined;
    this.read(
      draws,
      camera,
      { left: 0, top: 0, right: width, bottom: height },
      { left: 0, top: 0, width, height },
      1,
      occluders,
      true,
    );
    if (!this.target?.depthTexture) throw new Error('contour depth target is missing');
    return { ids: this.target.texture, depth: this.target.depthTexture };
  }

  read(
    draws: readonly IdDraw[],
    camera: Camera,
    box: ScreenBox,
    rect: Rect,
    dpr: number,
    occluders: readonly Mesh[] = [],
    gpuOnly = false,
  ): Uint32Array {
    // A lost context draws and reads nothing: no face shows. Its framebuffers are never complete.
    const gl = this.renderer.getContext();
    if (gl.isContextLost()) return new Uint32Array();
    const left = Math.max(0, Math.floor(box.left * dpr));
    const top = Math.max(0, Math.floor(box.top * dpr));
    const right = Math.min(Math.ceil(rect.width * dpr), Math.ceil(box.right * dpr));
    const bottom = Math.min(Math.ceil(rect.height * dpr), Math.ceil(box.bottom * dpr));
    const width = right - left,
      height = bottom - top;
    if (width <= 0 || height <= 0) return new Uint32Array();
    camera.updateMatrixWorld();
    const numbers = [
      rect.width,
      rect.height,
      dpr,
      ...camera.matrixWorld.elements,
      ...camera.projectionMatrix.elements,
    ];
    const objects: object[] = [camera];
    for (const draw of draws) {
      objects.push(draw.geometry, draw.styles.texture);
      numbers.push(draw.base, draw.faceCount, draw.styles.texture.version, draw.matrices.length);
      for (const matrix of draw.matrices) numbers.push(...matrix.elements);
      for (const plane of draw.planes) numbers.push(...plane.normal.toArray(), plane.constant);
      numbers.push(draw.clipIntersection ? 1 : 0);
    }
    for (const source of occluders) {
      source.updateWorldMatrix(true, false);
      objects.push(source, source.geometry);
      numbers.push(...source.matrixWorld.elements);
      if (source instanceof InstancedMesh) {
        numbers.push(source.count, source.instanceMatrix.version);
      }
    }
    const fullWidth = Math.ceil(rect.width * dpr);
    const fullHeight = Math.ceil(rect.height * dpr);
    const { maxTextureSize, maxRenderbufferSize } = this.limits();
    const limit = Math.min(maxRenderbufferSize, this.withDepth ? maxTextureSize : Infinity);
    const fullView = fullWidth <= limit && fullHeight <= limit;
    if (gpuOnly && !fullView) throw new RangeError('contour viewport exceeds GPU texture size');
    const targetWidth = fullView ? fullWidth : Math.min(width, limit);
    const targetHeight = fullView ? fullHeight : Math.min(height, limit);
    this.sizeTarget(targetWidth, targetHeight);
    const cache = this.cached;
    const valid =
      fullView &&
      cache &&
      numbers.length === cache.numbers.length &&
      numbers.every((n, i) => n === cache.numbers[i]) &&
      objects.length === cache.objects.length &&
      objects.every((o, i) => o === cache.objects[i]);
    if (valid)
      return gpuOnly ? new Uint32Array() : this.readIds(left, top, width, height, fullHeight);
    this.cached = undefined;
    const originalTarget = this.renderer.getRenderTarget();
    const clear = this.renderer.getClearColor(new Color()).clone();
    const alpha = this.renderer.getClearAlpha();
    const scissor = this.renderer.getScissor(new Vector4());
    const scissorTest = this.renderer.getScissorTest();
    const scene = new Scene();
    try {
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
        if (draw.material) copySectionClip(material, draw.material);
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
      const found = new Set<number>();
      for (let y = top; y < bottom; y += targetHeight) {
        for (let x = left; x < right; x += targetWidth) {
          const tileWidth = fullView ? fullWidth : Math.min(targetWidth, right - x);
          const tileHeight = fullView ? fullHeight : Math.min(targetHeight, bottom - y);
          this.sizeTarget(tileWidth, tileHeight);
          const target = this.target;
          if (!target) throw new Error('face ID render target is missing');
          this.renderer.setRenderTarget(target);
          if (!this.targetChecked) {
            if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
              this.target?.dispose();
              this.target = undefined;
              throw new Error('face ID framebuffer is incomplete');
            }
            this.targetChecked = true;
          }
          this.renderer.setScissor(0, 0, tileWidth, tileHeight);
          this.renderer.setScissorTest(true);
          this.renderer.setClearColor(0x000000, 0);
          this.renderer.clear(true, true, true);
          const tileCamera = fullView
            ? camera
            : this.cropCamera(camera, fullWidth, fullHeight, x, y, tileWidth, tileHeight);
          this.renderer.render(scene, tileCamera);
          const ids = gpuOnly
            ? new Uint32Array()
            : fullView
              ? this.readIds(left, top, width, height, fullHeight)
              : this.readIds(0, 0, tileWidth, tileHeight, tileHeight);
          for (const id of ids) found.add(id);
          if (fullView) break;
        }
        if (fullView) break;
      }
      if (fullView) this.cached = { numbers, objects };
      return Uint32Array.from(found);
    } finally {
      // The kept meshes leave the scene so it holds no reference to them.
      scene.clear();
      this.renderer.setRenderTarget(originalTarget);
      this.renderer.setClearColor(clear, alpha);
      this.renderer.setScissor(scissor);
      this.renderer.setScissorTest(scissorTest);
    }
  }

  private sizeTarget(width: number, height: number): void {
    if (!this.target) {
      this.target = new WebGLRenderTarget(width, height, {
        depthBuffer: true,
        stencilBuffer: true,
        magFilter: NearestFilter,
        minFilter: NearestFilter,
        ...(this.withDepth && {
          depthTexture: new DepthTexture(width, height, UnsignedInt248Type),
        }),
      });
      if (this.target.depthTexture) this.target.depthTexture.format = DepthStencilFormat;
      this.targetChecked = false;
    } else if (this.target.width !== width || this.target.height !== height) {
      this.target.setSize(width, height);
      this.invalidate();
    }
  }

  private cropCamera(
    camera: Camera,
    fullWidth: number,
    fullHeight: number,
    left: number,
    top: number,
    width: number,
    height: number,
  ): Camera {
    const cropped = camera.clone();
    cropped.projectionMatrix.premultiply(
      new Matrix4().set(
        fullWidth / width,
        0,
        0,
        (fullWidth - 2 * left - width) / width,
        0,
        fullHeight / height,
        0,
        (2 * top + height - fullHeight) / height,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        1,
      ),
    );
    cropped.projectionMatrixInverse.copy(cropped.projectionMatrix).invert();
    return cropped;
  }

  private readIds(
    left: number,
    top: number,
    width: number,
    height: number,
    rows: number,
  ): Uint32Array {
    const pixels = new Uint8Array(width * height * 4);
    const target = this.target;
    if (!target) throw new Error('face ID render target is missing');
    // WebGL reads from the bottom; box coordinates start at the top.
    this.renderer.readRenderTargetPixels(target, left, rows - top - height, width, height, pixels);
    const found = new Set<number>();
    for (let row = 0; row < height; row++) {
      const offset = row * width * 4;
      for (let i = offset; i < offset + width * 4; i += 4) {
        const id =
          (pixels[i] | (pixels[i + 1] << 8) | (pixels[i + 2] << 16) | (pixels[i + 3] << 24)) >>> 0;
        if (id) found.add(id);
      }
    }
    return Uint32Array.from(found);
  }

  /** Draws the IDs again on the next read, and checks the framebuffer again (a lost context). */
  invalidate(): void {
    this.cached = undefined;
    this.targetChecked = false;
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
        // The all pass excludes hidden faces and tests the visible side in the fragment shader.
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
    copySectionClip(material, original);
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
    this.release();
  }
}
