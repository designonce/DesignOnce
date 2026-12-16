// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Underlay surfaces (`depthMode: 'underlay'`) as one see-through layer under the rest. They are
// drawn first into a picture of their own, with depth as opaque surfaces are, so the picture holds
// each pixel's nearest underlay surface and only the edges in front of it. That picture is then
// drawn first in the view, blended over the background by each surface's own opacity and writing
// no depth, so every other surface draws over it whole. Drawn straight into the view, each
// surface's back faces, inner faces and hidden edges would all show through one another.

import {
  type Camera,
  Color,
  CustomBlending,
  HalfFloatType,
  type Material,
  Mesh,
  type Object3D,
  OneFactor,
  OneMinusSrcAlphaFactor,
  PlaneGeometry,
  type Scene,
  ShaderMaterial,
  SrcAlphaFactor,
  Vector2,
  type WebGLRenderer,
  WebGLRenderTarget,
  ZeroFactor,
} from 'three';
import { UNDERLAY_ORDER } from './variants.ts';

/**
 * How opaque an underlay's edges are for its opacity: an edge of an underlay at opacity `a` draws
 * at `min(1, a * UNDERLAY_EDGE_GAIN)`. Below 1, as an edge is a dark line over the face: so drawn,
 * it stands out from the face about as much as the face does from what is behind it, and a model
 * of many edges stays quiet.
 */
export const UNDERLAY_EDGE_GAIN = 0.4;

/** Whether `object` is drawn as an underlay: its surface, edges or contours. */
export function isUnderlay(object: Object3D): boolean {
  return object.renderOrder >= UNDERLAY_ORDER && object.renderOrder < UNDERLAY_ORDER + 1;
}

type Renderable = Object3D & {
  isMesh?: boolean;
  isLine?: boolean;
  isPoints?: boolean;
  isSprite?: boolean;
  material?: Material | Material[];
};

const drawable = (o: Renderable): boolean =>
  Boolean(o.isMesh || o.isLine || o.isPoints || o.isSprite);

/** The material properties the layer's passes change, to put back after. */
type Saved = {
  material: Material;
  depthWrite: boolean;
  colorWrite: boolean;
  blending: Material['blending'];
  blendSrc: Material['blendSrc'];
  blendDst: Material['blendDst'];
  blendSrcAlpha: Material['blendSrcAlpha'];
  blendDstAlpha: Material['blendDstAlpha'];
  opacity?: number;
};

const save = (material: Material): Saved => ({
  material,
  depthWrite: material.depthWrite,
  colorWrite: material.colorWrite,
  blending: material.blending,
  blendSrc: material.blendSrc,
  blendDst: material.blendDst,
  blendSrcAlpha: material.blendSrcAlpha,
  blendDstAlpha: material.blendDstAlpha,
  opacity: (material as ShaderMaterial).uniforms?.opacity?.value as number | undefined,
});

const restore = (s: Saved): void => {
  const m = s.material;
  m.depthWrite = s.depthWrite;
  m.colorWrite = s.colorWrite;
  m.blending = s.blending;
  m.blendSrc = s.blendSrc;
  m.blendDst = s.blendDst;
  m.blendSrcAlpha = s.blendSrcAlpha;
  m.blendDstAlpha = s.blendDstAlpha;
  const uniforms = (m as ShaderMaterial).uniforms;
  if (s.opacity !== undefined && uniforms?.opacity) uniforms.opacity.value = s.opacity;
};

const materialsOf = (o: Renderable): Material[] =>
  o.material === undefined ? [] : Array.isArray(o.material) ? o.material : [o.material];

export class UnderlayLayer {
  private target?: WebGLRenderTarget;
  /** The layer's picture over the whole view, drawn before every other surface. */
  readonly quad: Mesh<PlaneGeometry, ShaderMaterial>;

  constructor() {
    const material = new ShaderMaterial({
      uniforms: { layer: { value: null }, size: { value: new Vector2(1, 1) } },
      vertexShader: 'void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }',
      fragmentShader: `uniform sampler2D layer;
uniform vec2 size;
void main() {
  vec4 texel = texture2D(layer, gl_FragCoord.xy / size);
  if (texel.a <= 0.0) discard;
  // The layer holds colours times their alpha; the view blends colours as they are.
  gl_FragColor = linearToOutputTexel(vec4(texel.rgb / texel.a, min(texel.a, 1.0)));
}`,
      depthTest: false,
      depthWrite: false,
      transparent: false,
    });
    // Blended over the background in the opaque pass, before every other surface. The view's
    // alpha stays as it is: a canvas less than opaque would show the page behind it through the
    // layer, which lightens it.
    material.blending = CustomBlending;
    material.blendSrc = SrcAlphaFactor;
    material.blendDst = OneMinusSrcAlphaFactor;
    material.blendSrcAlpha = ZeroFactor;
    material.blendDstAlpha = OneFactor;
    this.quad = new Mesh(new PlaneGeometry(2, 2), material);
    this.quad.frustumCulled = false;
    this.quad.renderOrder = UNDERLAY_ORDER - 1;
    this.quad.visible = false;
    this.quad.name = 'underlay layer';
  }

  /**
   * Draws the underlay surfaces of `scene` into the layer at `width` × `height` pixels, and makes
   * the view's next draw of `scene` show the layer in their place. Gives a function that puts the
   * scene back as it was; call it after that draw. Does nothing where there is no underlay.
   */
  prepare(
    renderer: WebGLRenderer,
    scene: Scene,
    camera: Camera,
    width: number,
    height: number,
  ): () => void {
    const underlays: Renderable[] = [];
    const others: Renderable[] = [];
    scene.traverseVisible((object) => {
      const o = object as Renderable;
      if (!drawable(o) || o === this.quad) return;
      (isUnderlay(o) ? underlays : others).push(o);
    });
    if (underlays.length === 0) {
      this.release();
      return () => {};
    }
    const target = this.targetOf(width, height);
    const saved: Saved[] = [];
    for (const o of underlays) {
      const surface = o.renderOrder === UNDERLAY_ORDER;
      for (const m of materialsOf(o)) {
        saved.push(save(m));
        m.blending = CustomBlending;
        if (surface) {
          // The nearest surface replaces what is behind it: its colour times its opacity, and
          // its opacity. The layer holds colours times their alpha.
          m.depthWrite = true;
          m.blendSrc = SrcAlphaFactor;
          m.blendDst = ZeroFactor;
          m.blendSrcAlpha = OneFactor;
          m.blendDstAlpha = ZeroFactor;
        } else {
          // Edges and contours blend over the surface in front, colours times alpha as well.
          m.blendSrc = SrcAlphaFactor;
          m.blendDst = OneMinusSrcAlphaFactor;
          m.blendSrcAlpha = OneFactor;
          m.blendDstAlpha = OneMinusSrcAlphaFactor;
          const uniforms = (m as ShaderMaterial).uniforms;
          if (typeof uniforms?.opacity?.value === 'number')
            uniforms.opacity.value = Math.min(1, uniforms.opacity.value * UNDERLAY_EDGE_GAIN);
        }
      }
    }
    const background = scene.background;
    const clearColor = renderer.getClearColor(new Color());
    const clearAlpha = renderer.getClearAlpha();
    const before = renderer.getRenderTarget();
    for (const o of others) o.visible = false;
    try {
      scene.background = null;
      renderer.setClearColor(0x000000, 0);
      renderer.setRenderTarget(target);
      renderer.clear();
      renderer.render(scene, camera);
    } finally {
      scene.background = background;
      renderer.setClearColor(clearColor, clearAlpha);
      renderer.setRenderTarget(before);
      for (const o of others) o.visible = true;
      for (const s of saved) restore(s);
    }
    // In the view, the underlay surfaces draw nothing: the layer shows them. They still draw where
    // other passes put materials of their own in place of theirs, as the outlines' mask does.
    const hidden: Saved[] = [];
    for (const o of underlays)
      for (const m of materialsOf(o)) {
        hidden.push(save(m));
        m.colorWrite = false;
        m.depthWrite = false;
      }
    this.quad.material.uniforms.layer.value = target.texture;
    this.quad.material.uniforms.size.value.set(width, height);
    this.quad.visible = true;
    if (this.quad.parent !== scene) scene.add(this.quad);
    return () => {
      this.quad.visible = false;
      for (const s of hidden) restore(s);
    };
  }

  private targetOf(width: number, height: number): WebGLRenderTarget {
    const w = Math.max(1, Math.round(width));
    const h = Math.max(1, Math.round(height));
    if (!this.target) {
      this.target = new WebGLRenderTarget(w, h, { type: HalfFloatType, depthBuffer: true });
    } else if (this.target.width !== w || this.target.height !== h) {
      this.target.setSize(w, h);
    }
    return this.target;
  }

  /** Frees the layer's picture. */
  release(): void {
    this.target?.dispose();
    this.target = undefined;
    this.quad.visible = false;
  }

  dispose(): void {
    this.release();
    this.quad.removeFromParent();
    this.quad.geometry.dispose();
    this.quad.material.dispose();
  }
}
