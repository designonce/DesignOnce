// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Face styles on the GPU (DESIGN.md §5.4, §7.4). One texture per body: a column per face index and a
// row per instance. A texel holds the colour (red below 0: the part's own colour) and, in alpha,
// opacity plus 2 × the surface mode (0 shaded, 1 drawn as background (`edges`), 2 not drawn:
// `wireframe`, or hidden) plus 6 × the sides drawn (0 front, 1 back, 2 both).

import { Color, DataTexture, FloatType, type Material, RedFormat, RGBAFormat } from 'three';
import { SCAN_FRAGMENT_PARS, SCAN_OPACITY, type ScanUniforms, scanUniforms } from './scan.ts';
import {
  THREAD_FRAGMENT,
  THREAD_FRAGMENT_PARS,
  THREAD_VERTEX,
  THREAD_VERTEX_PARS,
  ThreadTexture,
} from './thread-shading.ts';

/** The surface options a face's texel holds. */
export type FaceStyle = {
  color?: string;
  opacity?: number;
  visible?: boolean;
  surface?: 'shaded' | 'edges' | 'wireframe';
  side?: 'front' | 'back' | 'double';
  /** The colour of the face's lines in the surface grid look; the look's own colour if none. */
  lineColor?: string;
};

const OWN_COLOUR: FaceStyle = {
  color: '',
  opacity: 1,
  visible: true,
  surface: 'shaded',
  side: 'front',
};

const SIDES = ['front', 'back', 'double'] as const;

/** The sides a texel's alpha draws, as an index into `SIDES`. */
function sideOf(alpha: number): number {
  return Math.floor(alpha / 6);
}

export class StyleTexture {
  texture: DataTexture;
  /** The threads the body's faces are shaded with, which the same materials read. */
  readonly threads = new ThreadTexture();
  /** The context's largest texture side, as last read: the context may be lost when this asks. */
  private readonly maxTextureSize: () => number;
  private faces = 1;
  private instances = 1;
  private readonly faceStyles = new Map<number, FaceStyle>();
  private readonly instanceStyles = new Map<string, FaceStyle>();
  /** How many texels have an opacity between 0 and 1, kept as texels are written. */
  private seeThrough = 0;
  /** How many texels draw each of `SIDES`, kept as texels are written. */
  private sideCounts = [1, 0, 0];
  /** A section shows the inside of every visible face, regardless of its authored side. */
  sectioned = false;

  /** The band a scan draws, shared by the scene's bodies (`scan.ts`). */
  scan: ScanUniforms = scanUniforms();
  /**
   * Which faces of which instances a scan sweeps over, a texel per face and instance as in
   * `texture` (1 scanned, 0 not); a 1 × 1 texture while no scan runs.
   */
  scanTexture: DataTexture = new DataTexture(new Float32Array(1), 1, 1, RedFormat, FloatType);
  /** The faces scanned in each instance (`all` for every face); `null` while no scan runs. */
  private scanRows: ReadonlyMap<number, ReadonlySet<number> | 'all'> | null = null;

  constructor(maxTextureSize: () => number = () => 16384) {
    this.maxTextureSize = maxTextureSize;
    this.texture = this.make();
    this.scanTexture.needsUpdate = true;
  }

  /** Sets the faces a scan sweeps over, by instance and face index; `null` when it ends. */
  setScan(rows: ReadonlyMap<number, ReadonlySet<number> | 'all'> | null): void {
    this.scanRows = rows;
    this.makeScan();
  }

  private makeScan(): void {
    const rows = this.scanRows;
    const width = rows ? this.faces : 1;
    const height = rows ? this.instances : 1;
    const data = new Float32Array(width * height);
    for (const [instance, faces] of rows ?? []) {
      if (instance >= height) continue;
      for (let f = 0; f < width; f += 1) {
        if (faces === 'all' || faces.has(f)) data[instance * width + f] = 1;
      }
    }
    this.scanTexture.dispose();
    this.scanTexture = new DataTexture(data, width, height, RedFormat, FloatType);
    this.scanTexture.needsUpdate = true;
  }

  /** True when a texel has an opacity below 1, so the body draws as transparent. */
  get transparent(): boolean {
    return this.seeThrough > 0;
  }

  /**
   * The sides the body's material must draw: `front` or `back` when every texel draws that side
   * alone, else `double`, and the shader leaves out the side each face does not draw.
   */
  get sides(): (typeof SIDES)[number] {
    const total = this.faces * this.instances;
    if (this.sectioned) return 'double';
    if (this.sideCounts[0] === total) return 'front';
    if (this.sideCounts[1] === total) return 'back';
    return 'double';
  }

  /** The style of a face in every instance that has none of its own. */
  setFace(faceIndex: number, style: FaceStyle): void {
    this.fit(faceIndex + 1, this.instances);
    this.faceStyles.set(faceIndex, { ...this.faceStyles.get(faceIndex), ...style });
    for (let i = 0; i < this.instances; i += 1) {
      this.write(i, faceIndex);
    }
  }

  /** The style of a face in one instance; `faceIndex` -1 means every face. */
  setInstance(instance: number, faceIndex: number, style: FaceStyle): void {
    this.fit(Math.max(this.faces, faceIndex + 1), Math.max(this.instances, instance + 1));
    const columns = faceIndex < 0 ? [...Array(this.faces).keys()] : [faceIndex];
    for (const f of columns) {
      const key = `${instance}:${f}`;
      this.instanceStyles.set(key, { ...this.instanceStyles.get(key), ...style });
      this.write(instance, f);
    }
  }

  /** Whether a face of an instance is drawn: shown, and not drawn as edges only. */
  drawn(instance: number, face: number): boolean {
    const style = {
      ...OWN_COLOUR,
      ...this.faceStyles.get(face),
      ...this.instanceStyles.get(`${instance}:${face}`),
    };
    return style.visible !== false && style.surface !== 'wireframe';
  }

  /** Whether a face contributes to a section outline, even when drawn without a fill. */
  sectionOutlineShown(instance: number, face: number): boolean {
    return this.drawn(instance, face) || this.contourShown(instance, face);
  }

  /** Whether this face may show its contour, including when it has no fill in wireframe. */
  contourShown(instance: number, face: number): boolean {
    const style = {
      ...OWN_COLOUR,
      ...this.faceStyles.get(face),
      ...this.instanceStyles.get(`${instance}:${face}`),
    };
    return (
      style.visible !== false &&
      style.surface !== 'edges' &&
      (style.surface === 'wireframe' || (style.opacity ?? 1) > 0)
    );
  }

  dispose(): void {
    this.texture.dispose();
    this.threads.dispose();
  }

  /** Makes room for at least this many faces and instances. */
  fit(faces: number, instances: number): void {
    // Test the allocated dimensions before replacing either texture. Doubling must stop at the
    // device limit even when the requested face count still fits.
    const limit = this.maxTextureSize();
    const nextFaces =
      faces > this.faces ? Math.min(limit, Math.max(faces, this.faces * 2)) : this.faces;
    const nextInstances = Math.max(instances, this.instances);
    if (faces > limit || nextInstances > limit) {
      throw new RangeError('style textures exceed MAX_TEXTURE_SIZE');
    }
    if (nextFaces === this.faces && nextInstances === this.instances) return;
    const texture = this.make(nextFaces, nextInstances);
    this.texture.dispose();
    this.faces = nextFaces;
    this.instances = nextInstances;
    this.texture = texture;
    this.seeThrough = 0;
    this.sideCounts = [nextFaces * nextInstances, 0, 0];
    for (let i = 0; i < this.instances; i += 1) {
      for (let f = 0; f < this.faces; f += 1) {
        this.write(i, f);
      }
    }
    if (this.scanRows) this.makeScan();
  }

  private make(faces = this.faces, instances = this.instances): DataTexture {
    // Every texel starts opaque, drawing its front.
    const data = new Float32Array(faces * instances * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = -1;
      data[i + 3] = 1;
    }
    const texture = new DataTexture(data, faces, instances, RGBAFormat, FloatType);
    texture.needsUpdate = true;
    return texture;
  }

  private write(instance: number, face: number): void {
    const style = {
      ...OWN_COLOUR,
      ...this.faceStyles.get(face),
      ...this.instanceStyles.get(`${instance}:${face}`),
    };
    const data = this.texture.image.data as Float32Array;
    const at = (instance * this.faces + face) * 4;
    if (style.color) {
      const n = Number.parseInt(style.color.slice(1), 16);
      data[at] = ((n >> 16) & 255) / 255;
      data[at + 1] = ((n >> 8) & 255) / 255;
      data[at + 2] = (n & 255) / 255;
    } else {
      data[at] = -1;
    }
    const mode =
      !style.visible || style.surface === 'wireframe' ? 2 : style.surface === 'edges' ? 1 : 0;
    const side = Math.max(SIDES.indexOf(style.side ?? 'front'), 0);
    const before = data[at + 3];
    data[at + 3] = Math.min(Math.max(style.opacity ?? 1, 0), 1) + 2 * mode + 6 * side;
    this.seeThrough += Number(seeThrough(data[at + 3])) - Number(seeThrough(before));
    this.sideCounts[sideOf(before)] -= 1;
    this.sideCounts[side] += 1;
    this.texture.needsUpdate = true;
  }
}

/** Whether a texel's alpha (see the top of the file) has an opacity between 0 and 1. */
function seeThrough(alpha: number): boolean {
  const opacity = (alpha - 6 * sideOf(alpha)) % 2;
  return opacity < 1 && opacity > 0;
}

/**
 * Which faces a material draws: `all`; `solid`, the faces drawn opaque (opacity 1, or drawn as
 * background); or `seeThrough`, the faces with an opacity below 1. A body with see-through faces
 * draws `solid` in Three.js's opaque pass, writing depth, then `seeThrough` in its transparent pass,
 * not writing depth, so its order of triangles does not decide what hides what. `cap` counts opaque
 * faces from both sides in a section stencil.
 */
export type StylePass = 'all' | 'solid' | 'seeThrough' | 'cap';

const PASS_DEFINE: Record<StylePass, number> = { all: 0, solid: 1, seeThrough: 2, cap: 3 };

/**
 * The style texture as a material that uses it holds it, in `userData.styleFaces`: a mask drawn in
 * its place (`outlines.ts`) reads the same texture to draw the same faces.
 */
export type StyleFaces = { styleMap: { value: DataTexture }; pass: StylePass };

/** The pass's number in the shaders' `STYLE_PASS`. */
export function stylePassDefine(pass: StylePass): number {
  return PASS_DEFINE[pass];
}

/** Vertex shader declarations that read a face's style (after `#include <common>`). */
export const STYLE_VERTEX_PARS = `attribute float faceIndex;
uniform sampler2D styleMap;
flat out vec4 vStyle;
flat out float vSide;`;

/** Vertex shader code that reads the face's style into `vStyle` and `vSide`. */
export const STYLE_VERTEX = `#ifdef USE_INSTANCING
int styleRow = gl_InstanceID;
#else
int styleRow = 0;
#endif
vStyle = texelFetch(styleMap, ivec2(int(faceIndex + 0.5), styleRow), 0);
vSide = floor(vStyle.a / 6.0);
vStyle.a -= 6.0 * vSide;`;

/** Fragment shader declarations for `STYLE_FACE_TEST`. `STYLE_PASS` is defined apart. */
export const STYLE_FRAGMENT_PARS = `flat in vec4 vStyle;
flat in float vSide;`;

/**
 * Fragment shader code that discards what `STYLE_PASS` does not draw: hidden faces, the sides a
 * face does not draw, and the faces of the other pass. It sets `styleMode` (0 drawn, 1 background).
 */
export const STYLE_FACE_TEST = `float styleMode = floor(vStyle.a / 2.0);
if (styleMode > 1.5) discard;
#if STYLE_PASS == 1 || STYLE_PASS == 2
// The sides of each face drawn: the side seen, where Three.js turns the winding over for a
// material that draws back faces. The \`all\` and \`cap\` passes count both sides.
bool styleFrontSeen = gl_FrontFacing;
#ifdef FLIP_SIDED
styleFrontSeen = !styleFrontSeen;
#endif
if (vSide < 0.5 && !styleFrontSeen) discard;
if (vSide > 0.5 && vSide < 1.5 && styleFrontSeen) discard;
#endif
#if STYLE_PASS == 1 || STYLE_PASS == 3
if (styleMode < 0.5 && vStyle.a < 1.0) discard;
#elif STYLE_PASS == 2
if (styleMode > 0.5 || vStyle.a >= 1.0) discard;
#endif`;

/**
 * Fragment shader code that sets `scanBandHere`, the scan's band at this fragment of a scanned face
 * (0 elsewhere, and in the `all` and `cap` passes), and `scanThrough`: an inspect scan draws the
 * face see-through here, in the see-through pass in place of the solid one.
 */
const SCAN_FACE_TEST = `float scanBandHere = 0.0;
#if STYLE_PASS == 1 || STYLE_PASS == 2
if (vScan > 0.5 && scanKind > 0.5) scanBandHere = scanBand();
#endif
bool scanThrough = scanKind > 1.5 && scanBandHere > 0.001 && vStyle.a < 2.0;`;

/**
 * Makes a material read its colours from a body's style texture, light its threads' faces as if
 * they had their ridges, and draw the faces of `pass`.
 */
export function useStyleTexture(
  material: Material,
  styles: () => StyleTexture,
  background: () => string,
  pass: StylePass = 'all',
): void {
  // Compiled in, not a uniform, so each pass has its own program. Three.js's own key is the source
  // of `onBeforeCompile`, which later changes to it (the thickness look's) still tell apart.
  material.customProgramCacheKey = () => `${material.onBeforeCompile.toString()}|pass ${pass}`;
  const uniforms = {
    styleMap: { value: styles().texture },
    threadMap: { value: styles().threads.texture },
    styleBackground: { value: new Color(1, 1, 1) },
    sectionInterior: { value: false },
    scanMask: { value: styles().scanTexture },
  };
  material.userData.styleFaces = { styleMap: uniforms.styleMap, pass } satisfies StyleFaces;
  material.onBeforeCompile = (shader) => {
    shader.uniforms.styleMap = uniforms.styleMap;
    shader.uniforms.threadMap = uniforms.threadMap;
    shader.uniforms.styleBackground = uniforms.styleBackground;
    shader.uniforms.sectionInterior = uniforms.sectionInterior;
    shader.uniforms.scanMask = uniforms.scanMask;
    Object.assign(shader.uniforms, styles().scan);
    shader.vertexShader = shader.vertexShader
      .replace(
        '#include <common>',
        `#include <common>\n${STYLE_VERTEX_PARS}\n${THREAD_VERTEX_PARS}\nuniform sampler2D scanMask;\nuniform float scanKind;\nflat out float vScan;`,
      )
      .replace(
        '#include <begin_vertex>',
        `#include <begin_vertex>\n${STYLE_VERTEX}\n${THREAD_VERTEX}
vScan = scanKind > 0.5 ? texelFetch(scanMask, ivec2(int(faceIndex + 0.5), styleRow), 0).r : 0.0;`,
      );
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        `#include <common>
#define STYLE_PASS ${PASS_DEFINE[pass]}
uniform vec3 styleBackground;
uniform bool sectionInterior;
${STYLE_FRAGMENT_PARS}
${THREAD_FRAGMENT_PARS}
${SCAN_FRAGMENT_PARS}
flat in float vScan;`,
      )
      .replace(
        '#include <color_fragment>',
        `#include <color_fragment>
${SCAN_FACE_TEST}
${STYLE_FACE_TEST.replace(
  'if (styleMode > 0.5 || vStyle.a >= 1.0) discard;',
  'if ((styleMode > 0.5 || vStyle.a >= 1.0) && !scanThrough) discard;',
)
  .replace(
    'if (vSide < 0.5 && !styleFrontSeen) discard;',
    'if (!sectionInterior && vSide < 0.5 && !styleFrontSeen) discard;',
  )
  .replace(
    'if (vSide > 0.5 && vSide < 1.5 && styleFrontSeen) discard;',
    'if (!sectionInterior && vSide > 0.5 && vSide < 1.5 && styleFrontSeen) discard;',
  )}
#if STYLE_PASS == 1
if (scanThrough) discard;
#endif
if (vStyle.r >= 0.0) diffuseColor.rgb = vStyle.rgb;
if (sectionInterior && !gl_FrontFacing) diffuseColor.rgb *= 0.65;
diffuseColor.a *= vStyle.a - 2.0 * styleMode;
if (scanThrough) diffuseColor.a *= mix(1.0, ${SCAN_OPACITY.toFixed(2)}, scanBandHere);`,
      )
      .replace(
        '#include <opaque_fragment>',
        `if (scanKind > 0.5 && scanKind < 1.5) outgoingLight = mix(outgoingLight, vec3(2.0), scanBandHere * 0.9);
#include <opaque_fragment>`,
      )
      .replace(
        '#include <normal_fragment_maps>',
        `#include <normal_fragment_maps>\n${THREAD_FRAGMENT}`,
      )
      .replace(
        '#include <colorspace_fragment>',
        `if (styleMode > 0.5 && styleMode < 1.5) gl_FragColor = vec4(styleBackground, 1.0);
#include <colorspace_fragment>`,
      );
  };
  material.onBeforeRender = () => {
    uniforms.styleMap.value = styles().texture;
    uniforms.threadMap.value = styles().threads.texture;
    uniforms.styleBackground.value.set(background());
    uniforms.sectionInterior.value = styles().sectioned;
    uniforms.scanMask.value = styles().scanTexture;
  };
}
