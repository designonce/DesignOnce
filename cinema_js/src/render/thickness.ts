// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Depth-tested entry and exit passes measure only the first solid along each camera ray.
import {
  Color,
  FloatType,
  Mesh,
  MeshStandardMaterial,
  NearestFilter,
  OrthographicCamera,
  PlaneGeometry,
  RGBAFormat,
  Scene,
  ShaderMaterial,
  Vector2,
  type WebGLRenderer,
  WebGLRenderTarget,
} from 'three';
import { type StyleTexture, useStyleTexture } from './style-texture.ts';

const NO_THICKNESS_COLOR = new Color('#9a9a9a');

// At grazing silhouettes, neighbouring triangles can rasterize entry and exit on different
// pixels. Smooth the measured lengths across their boundary without including empty pixels.
// Every sample still comes from the nearest entry and its first exit.
const thicknessSamples = `uniform sampler2D thicknessFront;
uniform sampler2D thicknessBack;
float measuredThickness(ivec2 p) {
  vec4 a = texelFetch(thicknessFront, p, 0);
  vec4 b = texelFetch(thicknessBack, p, 0);
  return a.a > 0.5 && b.a > 0.5 && b.r > a.r + 0.0001 ? b.r - a.r : -1.0;
}
float stableThickness(ivec2 p) {
  float centre = measuredThickness(p);
  if (centre < 0.0) return centre;
  float entryDepth = texelFetch(thicknessFront, p, 0).r;
  float total = 0.0;
  float weight = 0.0;
  ivec2 size = textureSize(thicknessFront, 0);
  for (int y = -2; y <= 2; ++y) for (int x = -2; x <= 2; ++x) {
    ivec2 neighbour = clamp(p + ivec2(x, y), ivec2(0), size - 1);
    // Do not blend an object behind a silhouette into the visible front volume.
    vec4 nearby = texelFetch(thicknessFront, neighbour, 0);
    vec4 centreFace = texelFetch(thicknessFront, p, 0);
    if (abs(nearby.r - entryDepth) > 1.0 || any(notEqual(nearby.gb, centreFace.gb))) continue;
    float value = measuredThickness(neighbour);
    float wx = x == 0 ? 6.0 : abs(x) == 1 ? 4.0 : 1.0;
    float wy = y == 0 ? 6.0 : abs(y) == 1 ? 4.0 : 1.0;
    if (value >= 0.0) { total += value * wx * wy; weight += wx * wy; }
  }
  return total / weight;
}`;

/** Write distance from the eye (perspective) or along the view axis (orthographic). */
export function depthShader(
  shader: { uniforms: Record<string, unknown>; vertexShader: string; fragmentShader: string },
  perspective: boolean,
  entry?: { value: WebGLRenderTarget['texture'] | null },
  identity = 0,
  cap = false,
): void {
  if (entry) shader.uniforms.lookEntry = entry;
  shader.uniforms.lookIdentity = { value: identity };
  shader.vertexShader = shader.vertexShader
    .replace(
      '#include <common>',
      '#include <common>\nout vec3 vLookPosition;\nflat out float vLookIdentity;\nflat out float vLookInstance;\nuniform float lookIdentity;',
    )
    .replace(
      '#include <project_vertex>',
      `#include <project_vertex>
vLookPosition = mvPosition.xyz;
vLookIdentity = lookIdentity;
#ifdef USE_INSTANCING
vLookInstance = float(gl_InstanceID);
#else
vLookInstance = 0.0;
#endif`,
    );
  shader.fragmentShader = shader.fragmentShader
    .replace(
      '#include <common>',
      `#include <common>
in vec3 vLookPosition;
flat in float vLookIdentity;
flat in float vLookInstance;
${entry ? 'uniform sampler2D lookEntry;' : ''}`,
    )
    .replace(
      '#include <dithering_fragment>',
      `float distanceAlongRay = ${perspective ? 'length(vLookPosition)' : '-vLookPosition.z'};
${
  entry
    ? `vec4 first = texelFetch(lookEntry, ivec2(gl_FragCoord.xy), 0);
if (first.a < 0.5 || distanceAlongRay <= first.r + 0.0001${cap && identity === 0 ? '' : ' || (first.g != 0.0 && (first.g != vLookIdentity || first.b != vLookInstance))'}) discard;`
    : ''
}
gl_FragColor = vec4(distanceAlongRay, ${cap && entry ? 'first.gb' : 'vec2(vLookIdentity, vLookInstance)'}, 1.0);`,
    );
}

export function depthSurface(
  styles: () => StyleTexture,
  background: () => string,
  perspective: boolean,
  entry?: { value: WebGLRenderTarget['texture'] | null },
  identity = 0,
): MeshStandardMaterial {
  const material = new MeshStandardMaterial();
  useStyleTexture(material, styles, background, 'all');
  const styled = material.onBeforeCompile;
  material.onBeforeCompile = (shader, renderer) => {
    styled.call(material, shader, renderer);
    depthShader(shader, perspective, entry, identity);
  };
  return material;
}

/** Depth targets and a GPU reduction of the largest visible first-volume thickness. */
export class ThicknessTargets {
  front?: WebGLRenderTarget;
  back?: WebGLRenderTarget;
  private levels: WebGLRenderTarget[] = [];
  size = new Vector2();
  private readonly reduceMaterial = new ShaderMaterial({
    uniforms: {
      thicknessFront: { value: null },
      thicknessBack: { value: null },
      previous: { value: null },
      firstLevel: { value: true },
    },
    vertexShader: `void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }`,
    fragmentShader: `${thicknessSamples}
uniform sampler2D previous;
uniform bool firstLevel;
void main() {
  float largest = 0.0;
  ivec2 size = firstLevel ? textureSize(thicknessFront, 0) : textureSize(previous, 0);
  ivec2 origin = ivec2(gl_FragCoord.xy) * 2;
  for (int y = 0; y < 2; ++y) for (int x = 0; x < 2; ++x) {
    ivec2 pixel = origin + ivec2(x, y);
    if (any(greaterThanEqual(pixel, size))) continue;
    if (firstLevel) {
      largest = max(largest, stableThickness(pixel));
    } else {
      largest = max(largest, texelFetch(previous, pixel, 0).r);
    }
  }
  gl_FragColor = vec4(largest, 0.0, 0.0, 1.0);
}`,
    depthTest: false,
    depthWrite: false,
  });
  private readonly quad = new Mesh(new PlaneGeometry(2, 2), this.reduceMaterial);
  private readonly scene = new Scene();
  private readonly camera = new OrthographicCamera(-1, 1, 1, -1, 0, 1);

  constructor() {
    this.scene.add(this.quad);
  }

  fit(width: number, height: number): void {
    if (this.front && this.size.x === width && this.size.y === height) return;
    this.dispose();
    this.size.set(width, height);
    const make = (w: number, h: number, depth: boolean) =>
      new WebGLRenderTarget(w, h, {
        type: FloatType,
        format: RGBAFormat,
        minFilter: NearestFilter,
        magFilter: NearestFilter,
        depthBuffer: depth,
        stencilBuffer: depth,
      });
    this.front = make(width, height, true);
    this.back = make(width, height, true);
    do {
      width = Math.ceil(width / 2);
      height = Math.ceil(height / 2);
      this.levels.push(make(width, height, false));
    } while (width > 1 || height > 1);
  }

  /** Return the one-pixel float texture; the colour shader reads its maximum without CPU readback. */
  reduce(renderer: WebGLRenderer): WebGLRenderTarget['texture'] {
    const uniforms = this.reduceMaterial.uniforms;
    if (!this.front || !this.back) throw new Error('Thickness targets must be fitted first');
    uniforms.thicknessFront.value = this.front.texture;
    uniforms.thicknessBack.value = this.back.texture;
    this.levels.forEach((level, i) => {
      uniforms.firstLevel.value = i === 0;
      if (i) uniforms.previous.value = this.levels[i - 1].texture;
      renderer.setRenderTarget(level);
      renderer.render(this.scene, this.camera);
    });
    return this.levels[this.levels.length - 1].texture;
  }

  destroy(): void {
    this.dispose();
    this.quad.geometry.dispose();
    this.reduceMaterial.dispose();
  }

  dispose(): void {
    this.front?.dispose();
    this.back?.dispose();
    for (const level of this.levels) level.dispose();
    this.levels = [];
    this.front = undefined;
    this.back = undefined;
  }
}

/** Uniforms of the opaque thickness material. */
export type ThicknessUniforms = {
  thicknessRange: { value: Vector2 };
  thicknessColors: { value: Color[] };
  thicknessCount: { value: number };
  thicknessFront: { value: WebGLRenderTarget['texture'] | null };
  thicknessBack: { value: WebGLRenderTarget['texture'] | null };
  thicknessMaximum: { value: WebGLRenderTarget['texture'] | null };
  thicknessAuto: { value: boolean };
};

export function useThickness(material: MeshStandardMaterial, colors: string[]): ThicknessUniforms {
  const uniforms: ThicknessUniforms = {
    thicknessRange: { value: new Vector2(0, 1) },
    thicknessColors: {
      value: [0, 1, 2, 3].map((i) => new Color(colors[Math.min(i, colors.length - 1)])),
    },
    thicknessCount: { value: colors.length },
    thicknessFront: { value: null },
    thicknessBack: { value: null },
    thicknessMaximum: { value: null },
    thicknessAuto: { value: true },
  };
  const styled = material.onBeforeCompile;
  material.onBeforeCompile = (shader, renderer) => {
    styled.call(material, shader, renderer);
    Object.assign(shader.uniforms, uniforms);
    shader.uniforms.thicknessNone = { value: NO_THICKNESS_COLOR };
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        `#include <common>
uniform vec2 thicknessRange;
uniform vec3 thicknessColors[4];
uniform int thicknessCount;
uniform vec3 thicknessNone;
uniform sampler2D thicknessMaximum;
uniform bool thicknessAuto;
${thicknessSamples}`,
      )
      .replace(
        'diffuseColor.a *= vStyle.a - 2.0 * styleMode;',
        `diffuseColor.a *= vStyle.a - 2.0 * styleMode;
float thickness = stableThickness(ivec2(gl_FragCoord.xy));
if (thickness < 0.0) {
  diffuseColor.rgb = thicknessNone;
} else {
  float upper = thicknessAuto ? max(texelFetch(thicknessMaximum, ivec2(0), 0).r, 1e-6) : thicknessRange.y;
  float span = max(upper - thicknessRange.x, 1e-9);
  float at = clamp((thickness - thicknessRange.x) / span, 0.0, 1.0) * float(thicknessCount - 1);
  int below = min(int(floor(at)), thicknessCount - 2);
  diffuseColor.rgb = mix(thicknessColors[below], thicknessColors[below + 1], at - float(below));
}`,
      )
      .replace(
        '#include <tonemapping_fragment>',
        `gl_FragColor.rgb = diffuseColor.rgb;
gl_FragColor.a = 1.0;
#include <tonemapping_fragment>`,
      );
  };
  return uniforms;
}
