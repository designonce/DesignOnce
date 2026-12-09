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

/** Reads the visible face ids in a cropped view of the selection box. */
export class FaceIdPass {
  private target?: WebGLRenderTarget;
  private readonly renderer: WebGLRenderer;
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
    if (!this.target)
      this.target = new WebGLRenderTarget(width, height, {
        depthBuffer: true,
        stencilBuffer: true,
      });
    else this.target.setSize(width, height);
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
    const materials: ShaderMaterial[] = [];
    const meshes: InstancedMesh[] = [];
    const capMaterials: MeshBasicMaterial[] = [];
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
      for (const draw of draws) {
        if (!draw.faceCount || !draw.matrices.length) continue;
        const material = new ShaderMaterial({
          glslVersion: GLSL3,
          side: DoubleSide,
          clipping: true,
          clippingPlanes: [...draw.planes],
          clipIntersection: draw.clipIntersection,
          uniforms: { styleMap: { value: draw.styles.texture } },
          // The all pass excludes hidden faces and preserves both sides for depth occlusion.
          defines: { STYLE_PASS: stylePassDefine('all') },
          vertexShader: `#include <clipping_planes_pars_vertex>
${STYLE_VERTEX_PARS}
flat out uint vId;
void main() {
  ${STYLE_VERTEX}
  uint instanceId = 0u;
  vec4 placed = vec4(position, 1.0);
#ifdef USE_INSTANCING
  instanceId = uint(gl_InstanceID);
  placed = instanceMatrix * placed;
#endif
  vId = uint(${draw.base + 1}) + instanceId * uint(${draw.faceCount}) + uint(faceIndex + 0.5);
  vec4 mvPosition = modelViewMatrix * placed;
  gl_Position = projectionMatrix * mvPosition;
  #include <clipping_planes_vertex>
}`,
          fragmentShader: `#include <clipping_planes_pars_fragment>
${STYLE_FRAGMENT_PARS}
flat in uint vId;
out vec4 outColor;
void main() {
  #include <clipping_planes_fragment>
  ${STYLE_FACE_TEST}
  outColor = vec4(float(vId & 255u), float((vId >> 8u) & 255u),
                  float((vId >> 16u) & 255u), float((vId >> 24u) & 255u)) / 255.0;
}`,
        });
        materials.push(material);
        const mesh = new InstancedMesh(draw.geometry, material, draw.matrices.length);
        mesh.frustumCulled = false;
        draw.matrices.forEach((matrix, i) => {
          mesh.setMatrixAt(i, matrix);
        });
        meshes.push(mesh);
        scene.add(mesh);
      }
      for (const source of occluders) {
        source.updateWorldMatrix(true, false);
        const copy = source.clone();
        copy.matrixAutoUpdate = false;
        copy.matrix.copy(source.matrixWorld);
        if (source instanceof InstancedMesh && copy instanceof InstancedMesh) {
          meshes.push(copy);
          copy.instanceMatrix = source.instanceMatrix;
          copy.onBeforeRender = (...args) => {
            source.onBeforeRender(...args);
            copy.instanceMatrix = source.instanceMatrix;
          };
        }
        if (source.name === 'section cap') {
          const material = new MeshBasicMaterial({ color: 0, opacity: 0, transparent: false });
          const original = source.material as MeshBasicMaterial;
          material.side = original.side;
          material.clippingPlanes = original.clippingPlanes;
          material.stencilWrite = original.stencilWrite;
          material.stencilRef = original.stencilRef;
          material.stencilFunc = original.stencilFunc;
          material.stencilFail = original.stencilFail;
          material.stencilZFail = original.stencilZFail;
          material.stencilZPass = original.stencilZPass;
          copy.material = material;
          capMaterials.push(material);
          copy.onAfterRender = (renderer) => renderer.clearStencil();
        }
        scene.add(copy);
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
      for (const mesh of meshes) mesh.dispose();
      for (const material of materials) material.dispose();
      for (const material of capMaterials) material.dispose();
      this.renderer.setRenderTarget(originalTarget);
      this.renderer.setClearColor(clear, alpha);
    }
  }

  dispose(): void {
    this.target?.dispose();
    this.target = undefined;
  }
}
