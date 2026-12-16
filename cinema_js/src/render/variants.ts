// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// How an instance's surface is drawn, beyond its colours: its blend mode, depth mode, the sides
// drawn and a computed look, as Cinema's `blend-mode`, `depth-mode`, `side` and
// `computed-material`. Three.js sets these for a whole material, so a body whose instances differ
// draws each different set with a mesh of its own (scene.ts).

import {
  AdditiveBlending,
  BackSide,
  CustomBlending,
  DoubleSide,
  DstColorFactor,
  FrontSide,
  type Material,
  type Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  NormalBlending,
  OneFactor,
  OneMinusSrcAlphaFactor,
  OneMinusSrcColorFactor,
  SrcAlphaFactor,
  Vector2,
  ZeroFactor,
} from 'three';
import {
  type BlendMode,
  type ComputedMaterial,
  type DepthMode,
  THICKNESS_COLORS,
} from '../core/style.ts';
import { type StylePass, type StyleTexture, useStyleTexture } from './style-texture.ts';
import { type ThicknessUniforms, useThickness } from './thickness.ts';

export type RenderStyle = {
  blendMode: BlendMode;
  depthMode: DepthMode;
  side: 'front' | 'back' | 'double';
  computedMaterial: ComputedMaterial;
  /** A line round what shows of the instance (`#rrggbb`; `outlines.ts`); `null` for none. */
  outline: string | null;
  /** `front`: the whole outline, over everything; `normal` (the default): where the instance shows. */
  outlineDepth?: 'normal' | 'front';
  /** The `thickness` look's range, or `null` for the range of everything drawn with it. */
  thickness?: { min: number; max: number } | null;
  /** The `thickness` look's colours, thinnest first. */
  thicknessColors?: readonly string[];
};

export const DEFAULT_RENDER: Readonly<RenderStyle> = Object.freeze({
  blendMode: 'normal',
  depthMode: 'normal',
  side: 'front',
  computedMaterial: 'none',
  outline: null,
});

/** A key that is the same for two instances exactly when they draw with the same material. */
export function renderKey(r: RenderStyle): string {
  const look =
    r.computedMaterial === 'thickness'
      ? `${JSON.stringify(r.thickness ?? null)}|${(r.thicknessColors ?? THICKNESS_COLORS).join(',')}`
      : '';
  const outline = r.outline ? `${r.outline}${r.outlineDepth === 'front' ? ' front' : ''}` : '';
  return `${r.blendMode}|${r.depthMode}|${r.side}|${r.computedMaterial}|${outline}|${look}`;
}

/**
 * The draw order of a surface: `underlay` first, then the model; `overlay` after the depth is
 * cleared (order 5, `DEPTH_CLEAR_ORDER` just before it); `xray` last, through everything. Overlay
 * and x-ray surfaces are drawn in Three.js's transparent pass, which comes after every opaque
 * object, so that the depth is cleared after the whole model and its see-through parts. Underlay
 * surfaces (`UNDERLAY_ORDER`) are drawn into a layer of their own first, which the view then draws
 * before every other surface (`underlay.ts`), so every other surface draws over them.
 */
export function renderOrder(r: RenderStyle): number {
  return r.depthMode === 'xray'
    ? 6
    : r.depthMode === 'overlay'
      ? 5
      : r.depthMode === 'underlay'
        ? UNDERLAY_ORDER
        : 0;
}

export const DEPTH_CLEAR_ORDER = 4.99;
/** The draw order of underlay surfaces: before the rest of the opaque pass. */
export const UNDERLAY_ORDER = -10;

/**
 * Makes `material` draw as an underlay, or not: in the opaque pass, so before every see-through
 * surface, blended over what is drawn already by its alpha (Three.js blends an opaque material only
 * with a custom blending), and writing no depth, so every other surface draws over it. `blend` is
 * the blending it has when it is not an underlay.
 */
export function setUnderlay(material: Material, on: boolean, blend = NormalBlending): void {
  if (on) {
    material.transparent = false;
    material.depthWrite = false;
    if (material.blending === NormalBlending) {
      material.blending = CustomBlending;
      material.blendSrc = SrcAlphaFactor;
      material.blendDst = OneMinusSrcAlphaFactor;
      // The alpha of what is drawn stays: a canvas less than opaque shows the page through it.
      material.blendSrcAlpha = ZeroFactor;
      material.blendDstAlpha = OneFactor;
    }
  } else if (material.blending === CustomBlending && material.blendSrc === SrcAlphaFactor) {
    material.blending = blend;
    material.blendSrcAlpha = null;
    material.blendDstAlpha = null;
  }
}

/**
 * The material of a body's surface drawn with `r`; its faces' styles come from `styles`. A standard
 * surface draws the faces drawn opaque, and keeps a partner for its see-through faces
 * (`seeThroughOf`), which the scene draws too while the body has any.
 */
export function surfaceMaterial(
  r: RenderStyle,
  styles: () => StyleTexture,
  background: () => string,
  baseColor: string,
): Material {
  let material: Material;
  if (r.computedMaterial === 'scene-normal' || r.computedMaterial === 'depth-map') {
    material = computedSurface(r.computedMaterial);
  } else {
    const solid = standardSurface(r, styles, background, baseColor, 'solid');
    if (r.computedMaterial !== 'thickness') {
      const seeThrough = standardSurface(r, styles, background, baseColor, 'seeThrough');
      applyRender(seeThrough, r);
      // An underlay's see-through faces stay in the opaque pass, before the rest.
      if (r.depthMode !== 'underlay') seeThrough.transparent = true;
      seeThrough.depthWrite = false;
      solid.userData.seeThrough = seeThrough;
    }
    material = solid;
  }
  applyRender(material, r);
  if (r.computedMaterial === 'thickness') {
    material.transparent = false;
    material.depthTest = true;
    material.depthWrite = true;
    material.blending = NormalBlending;
  }
  return material;
}

function standardSurface(
  r: RenderStyle,
  styles: () => StyleTexture,
  background: () => string,
  baseColor: string,
  pass: StylePass,
): MeshStandardMaterial {
  const standard = new MeshStandardMaterial({
    color: baseColor,
    metalness: 0.16,
    roughness: 0.54,
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });
  useStyleTexture(standard, styles, background, r.computedMaterial === 'thickness' ? 'all' : pass);
  if (r.computedMaterial === 'thickness') {
    const uniforms = useThickness(standard, [...(r.thicknessColors ?? THICKNESS_COLORS)]);
    standard.userData.thickness = {
      uniforms,
      range: r.thickness ?? null,
    } satisfies ThicknessLook;
  }
  return standard;
}

/** World normals and linear view distance, independent of lighting and clip-plane near/far. */
function computedSurface(look: 'scene-normal' | 'depth-map'): MeshBasicMaterial {
  const material = new MeshBasicMaterial();
  const range = { value: new Vector2(0, 1) };
  if (look === 'depth-map') material.userData.depthRange = range;
  material.onBeforeCompile = (shader) => {
    if (look === 'depth-map') shader.uniforms.lookDepthRange = range;
    shader.vertexShader = shader.vertexShader
      .replace(
        '#include <common>',
        `#include <common>
out vec3 vLookNormal;
out float vLookDistance;`,
      )
      .replace(
        '#include <project_vertex>',
        `#include <project_vertex>
mat3 lookTransform = mat3(modelMatrix);
#ifdef USE_INSTANCING
lookTransform = mat3(modelMatrix * instanceMatrix);
#endif
vLookNormal = transpose(inverse(lookTransform)) * normal;
vLookDistance = -mvPosition.z;`,
      );
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        `#include <common>
in vec3 vLookNormal;
in float vLookDistance;
${look === 'depth-map' ? 'uniform vec2 lookDepthRange;' : ''}`,
      )
      .replace(
        '#include <dithering_fragment>',
        `${
          look === 'scene-normal'
            ? 'gl_FragColor.rgb = normalize(vLookNormal) * 0.5 + 0.5;'
            : `float t = clamp((vLookDistance - lookDepthRange.x) / max(lookDepthRange.y - lookDepthRange.x, 1e-6), 0.0, 1.0);
gl_FragColor.rgb = t < 0.5
  ? mix(vec3(0.08, 0.25, 0.85), vec3(0.12, 0.85, 0.52), t * 2.0)
  : mix(vec3(0.12, 0.85, 0.52), vec3(0.95, 0.20, 0.12), (t - 0.5) * 2.0);`
        }
#include <dithering_fragment>`,
      );
  };
  material.customProgramCacheKey = () => look;
  return material;
}

/** The partner of a standard surface that draws its see-through faces. */
export function seeThroughOf(material: Material): MeshStandardMaterial | undefined {
  return material.userData.seeThrough as MeshStandardMaterial | undefined;
}

/** Frees a surface material and its see-through partner. */
export function disposeSurface(material: Material): void {
  seeThroughOf(material)?.dispose();
  material.dispose();
}

/** What a thickness material keeps: its uniforms, and its own range or `null` for the shared one. */
export type ThicknessLook = {
  uniforms: ThicknessUniforms;
  range: { min: number; max: number } | null;
};

/** Sets the blending, depth and sides of `material` for `r`. */
export function applyRender(material: Material, r: RenderStyle): void {
  material.side = r.side === 'back' ? BackSide : r.side === 'double' ? DoubleSide : FrontSide;
  material.premultipliedAlpha = r.blendMode === 'premultiplied';
  switch (r.blendMode) {
    case 'normal':
      material.blending = NormalBlending;
      break;
    case 'add':
      material.blending = AdditiveBlending;
      break;
    case 'multiply':
      // The colour behind times the surface's colour.
      material.blending = CustomBlending;
      material.blendSrc = DstColorFactor;
      material.blendDst = OneMinusSrcAlphaFactor;
      break;
    case 'premultiplied':
      material.blending = CustomBlending;
      material.blendSrc = OneFactor;
      material.blendDst = OneMinusSrcAlphaFactor;
      break;
    case 'screen':
      // 1 - (1 - behind)(1 - surface): lightens, never darkens.
      material.blending = CustomBlending;
      material.blendSrc = OneFactor;
      material.blendDst = OneMinusSrcColorFactor;
      break;
  }
  const blended = r.blendMode !== 'normal';
  const layered = r.depthMode !== 'normal';
  material.transparent = blended || layered;
  material.depthWrite = !blended && r.depthMode !== 'xray';
  material.depthTest = r.depthMode !== 'xray';
  if (r.depthMode === 'underlay') setUnderlay(material, true);
}

/** The standard surface material of a body's mesh: its first, while it draws two groups. */
export function solidOf(object: Mesh): Material {
  // In the surface grid look the mesh draws other materials, and keeps its standard one here.
  const kept = object.userData.solid as Material | undefined;
  if (kept) return kept;
  return Array.isArray(object.material) ? object.material[0] : object.material;
}
