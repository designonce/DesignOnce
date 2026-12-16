// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The surface grid look (the `surfaceGrid` option, core/surface-grid.ts): every face drawn as
// lines a fixed distance apart along its own surface, as a CAD program's wireframe draws them.
//
// Each body keeps a table of its faces' surfaces (`SurfaceFrames`), read by face index. The
// fragment shader finds the surface's coordinates at each pixel from the point's position in the
// body's frame, in mm along the surface, and draws a line where one is a whole number of
// `spacing`s, of a fixed width in pixels from the coordinate's screen derivative:
//
// - a plane: its own x and y;
// - a cylinder, cone, sphere, torus or other turned surface: the angle about the axis, with a
//   whole number of lines round it, about `spacing` apart at the face's mean radius; and the
//   distance along the profile (the height, the length down a cone's side, the arc of a sphere
//   or of a torus's tube);
// - a face with no known surface: planes across the body's x, y and z, each faded out where the
//   face lies along it.
//
// A body draws three passes over its triangles. The front pass writes depth, the
// viewer background colour (or transparent paper) and the lines, and an outline where the surface turns away from the view. The
// behind pass draws in Three.js's transparent pass, after every opaque surface, only where its
// depth is behind what is drawn, so lines on hidden surfaces show at `dim` strength. The
// see-through pass draws the lines and outline of faces with an opacity below 1, which the front
// pass leaves out, at that opacity, without the background colour or depth, so they hide nothing.
//
// A face draws its lines in the colour the body's `GridTints` table gives it by instance and face:
// a highlight's colour where it is hovered or selected, in place of the translucent fill drawn over
// faces in the other looks; otherwise its style's `lineColor`, if it has one.

import {
  Color,
  DataTexture,
  DoubleSide,
  FloatType,
  GreaterDepth,
  type Material,
  MeshBasicMaterial,
  RGBAFormat,
} from 'three';
import type { SurfaceGridLook } from '../core/surface-grid.ts';
import type { FaceMesh, SurfaceFrame } from '../kernel/mesh.ts';
import { type StyleTexture, useStyleTexture } from './style-texture.ts';

/** Each face's four RGBA texels in a body's table. */
const TEXELS_PER_FACE = 4;
/** The table's width in texels; faces run on to the next row. */
const TABLE_WIDTH = 1024;

/** The surface kinds, by the number the shader reads. 0 is a face with no known surface. */
const KIND_NUMBERS: Record<SurfaceFrame['kind'], number> = {
  plane: 1,
  cylinder: 2,
  cone: 3,
  sphere: 4,
  torus: 5,
  revolved: 6,
};

/**
 * Writes a face's surface as the shader reads it, 16 numbers from `at`:
 * `origin, kind`, `x, radius`, `z, half angle or minor radius`, `mean distance from the axis`.
 * The mean distance of the face's points from a turned surface's axis sets how many lines go round
 * it, so that they close up and are about `spacing` apart. A face with no frame gets kind 0.
 */
export function writeFrame(face: FaceMesh, out: Float32Array, at: number): void {
  out.fill(0, at, at + 16);
  const frame = face.surface;
  if (!frame) return;
  const [ox, oy, oz] = frame.origin;
  const [zx, zy, zz] = frame.z;
  out.set([ox, oy, oz, KIND_NUMBERS[frame.kind]], at);
  out.set([frame.x[0], frame.x[1], frame.x[2], frame.radius ?? 0], at + 4);
  out.set([zx, zy, zz, frame.halfAngle ?? frame.minorRadius ?? 0], at + 8);
  let sum = 0;
  const points = face.positions;
  for (let i = 0; i < points.length; i += 3) {
    const dx = points[i] - ox;
    const dy = points[i + 1] - oy;
    const dz = points[i + 2] - oz;
    const along = dx * zx + dy * zy + dz * zz;
    sum += Math.sqrt(Math.max(0, dx * dx + dy * dy + dz * dz - along * along));
  }
  out[at + 12] = points.length > 0 ? sum / (points.length / 3) : 0;
}

/** One body's table of face surfaces, made again when its faces change. */
export class SurfaceFrames {
  texture: DataTexture;
  stale = true;

  constructor() {
    this.texture = make(1);
  }

  /** Writes every face, by its style texture index. */
  update(faces: Iterable<[index: number, face: FaceMesh]>, count: number): void {
    const rows = Math.max(1, Math.ceil((count * TEXELS_PER_FACE) / TABLE_WIDTH));
    if (rows !== this.texture.image.height) {
      this.texture.dispose();
      this.texture = make(rows);
    }
    const data = this.texture.image.data as Float32Array;
    data.fill(0);
    for (const [index, face] of faces) writeFrame(face, data, index * TEXELS_PER_FACE * 4);
    this.texture.needsUpdate = true;
    this.stale = false;
  }

  dispose(): void {
    this.texture.dispose();
  }
}

function make(rows: number): DataTexture {
  const data = new Float32Array(TABLE_WIDTH * rows * 4);
  const texture = new DataTexture(data, TABLE_WIDTH, rows, RGBAFormat, FloatType);
  texture.needsUpdate = true;
  return texture;
}

/**
 * One body's line colours, a texel for each face of each instance as the style texture lays them
 * out: the colour in linear RGB, and alpha 1 where the face has one.
 */
export class GridTints {
  texture: DataTexture;
  stale = true;

  constructor() {
    this.texture = tintTexture(1, 1);
  }

  /** Clears every texel, for `faces` faces of `instances` instances. */
  clear(faces: number, instances: number): void {
    const width = Math.max(1, faces);
    const height = Math.max(1, instances);
    if (width !== this.texture.image.width || height !== this.texture.image.height) {
      this.texture.dispose();
      this.texture = tintTexture(width, height);
    } else {
      (this.texture.image.data as Float32Array).fill(0);
    }
    this.texture.needsUpdate = true;
    this.stale = false;
  }

  /** Whether the table has a texel for every one of `faces` faces of `instances` instances. */
  fits(faces: number, instances: number): boolean {
    return (
      this.texture.image.width === Math.max(1, faces) &&
      this.texture.image.height === Math.max(1, instances)
    );
  }

  set(instance: number, face: number, color: string): void {
    const { width, height } = this.texture.image;
    if (face < 0 || face >= width || instance < 0 || instance >= height) return;
    const c = new Color(color);
    (this.texture.image.data as Float32Array).set(
      [c.r, c.g, c.b, 1],
      (instance * width + face) * 4,
    );
    this.texture.needsUpdate = true;
  }

  dispose(): void {
    this.texture.dispose();
  }
}

function tintTexture(width: number, height: number): DataTexture {
  const texture = new DataTexture(
    new Float32Array(width * height * 4),
    width,
    height,
    RGBAFormat,
    FloatType,
  );
  texture.needsUpdate = true;
  return texture;
}

/** The look's values in the shaders, shared by every body's materials. */
export class GridUniforms {
  readonly gridSpacing = { value: 5 };
  /** Line width in device pixels. */
  readonly gridWidth = { value: 1 };
  readonly gridInk = { value: new Color() };
  readonly gridPaper = { value: new Color() };
  /** 1 for a coloured background, 0 for a transparent one. */
  readonly gridPaperAlpha = { value: 1 };
  readonly gridDim = { value: 0.35 };

  set(look: SurfaceGridLook, paper: string): void {
    this.gridSpacing.value = look.spacing;
    this.gridInk.value.set(look.color);
    this.setPaper(paper);
    this.gridDim.value = look.dim;
  }

  setPaper(paper: string): void {
    const transparent = paper === 'transparent';
    this.gridPaper.value.set(transparent ? '#000000' : paper);
    this.gridPaperAlpha.value = transparent ? 0 : 1;
  }
}

const VERTEX_PARS = `uniform sampler2D gridTints;
flat out float vGridFace;
flat out vec4 vGridTint;
out vec3 vGridPos;
out vec3 vGridNormal;
out vec3 vGridView;
out vec3 vGridViewNormal;`;

const VERTEX_BEGIN = `vGridFace = faceIndex;
#ifdef USE_INSTANCING
vGridTint = texelFetch(gridTints, ivec2(int(faceIndex + 0.5), gl_InstanceID), 0);
#else
vGridTint = texelFetch(gridTints, ivec2(int(faceIndex + 0.5), 0), 0);
#endif
vGridPos = position;
vGridNormal = normal;
vec3 gridNormal = normal;
#ifdef USE_INSTANCING
gridNormal = mat3(instanceMatrix) * gridNormal;
#endif
vGridViewNormal = normalMatrix * gridNormal;`;

const FRAGMENT_PARS = `uniform sampler2D gridFrames;
uniform float gridSpacing;
uniform float gridWidth;
uniform vec3 gridInk;
uniform vec3 gridPaper;
uniform float gridPaperAlpha;
uniform float gridDim;
flat in float vGridFace;
flat in vec4 vGridTint;
in vec3 vGridPos;
in vec3 vGridNormal;
in vec3 vGridView;
in vec3 vGridViewNormal;

const float GRID_TAU = 6.283185307179586;

// The lines' colour: the face's own from the tints table, if it has one.
vec3 gridLineInk() {
  return vGridTint.a > 0.5 ? vGridTint.rgb : gridInk;
}

vec4 gridTexel(int i) {
  int t = int(vGridFace + 0.5) * ${TEXELS_PER_FACE} + i;
  return texelFetch(gridFrames, ivec2(t % ${TABLE_WIDTH}, t / ${TABLE_WIDTH}), 0);
}

// How much of this pixel a line at whole values of c covers, given c's change across a pixel.
// Lines fade out where cells come closer than a few pixels, so they do not fill the face.
float gridCover(float c, float w) {
  float d = abs(fract(c - 0.5) - 0.5) / max(w, 1e-6);
  float halfWidth = 0.5 * gridWidth;
  return (1.0 - smoothstep(halfWidth - 0.5, halfWidth + 0.5, d)) * (1.0 - smoothstep(0.15, 0.4, w));
}

// The lines at this pixel, 0 to 1. Every coordinate and derivative is found outside branches, so
// the derivatives are defined where faces of different kinds meet.
float gridLines() {
  vec4 t0 = gridTexel(0);
  vec4 t1 = gridTexel(1);
  vec4 t2 = gridTexel(2);
  vec4 t3 = gridTexel(3);
  float kind = t0.w;
  float s = gridSpacing;
  vec3 X = t1.xyz;
  vec3 Z = t2.xyz;
  vec3 Y = cross(Z, X);
  vec3 d = vGridPos - t0.xyz;
  vec3 q = vec3(dot(d, X), dot(d, Y), dot(d, Z));
  float rho = length(q.xy);

  // Round the axis: a whole number of lines, about s apart at the mean radius. The second angle
  // jumps at another place, so the smaller derivative of the two is right at either jump.
  float count = max(1.0, floor(GRID_TAU * t3.x / s + 0.5));
  float around = atan(q.y, q.x) / GRID_TAU * count;
  float aroundOther = atan(-q.y, -q.x) / GRID_TAU * count;

  // Along the profile.
  float along = q.z / s;
  if (kind > 2.5 && kind < 3.5) along = q.z / max(cos(t2.w), 1e-3) / s;
  if (kind > 3.5 && kind < 4.5) along = asin(clamp(q.z / max(t1.w, 1e-9), -1.0, 1.0)) * t1.w / s;
  float tubeCount = max(1.0, floor(GRID_TAU * t2.w / s + 0.5));
  float tube = atan(q.z, rho - t1.w) / GRID_TAU * tubeCount;
  float tubeOther = atan(-q.z, t1.w - rho) / GRID_TAU * tubeCount;
  bool torus = kind > 4.5 && kind < 5.5;
  float alongOther = torus ? tubeOther : along;
  if (torus) along = tube;

  // A plane's own x and y.
  vec2 flat2 = q.xy / s;

  // Planes across the body's axes, for a face with no known surface.
  vec3 cut = vGridPos / s;

  float wAround = min(fwidth(around), fwidth(aroundOther));
  float wAlong = min(fwidth(along), fwidth(alongOther));
  vec2 wFlat = fwidth(flat2);
  vec3 wCut = fwidth(cut);

  if (kind < 0.5) {
    vec3 n = normalize(vGridNormal);
    vec3 keep = smoothstep(0.15, 0.4, sqrt(max(vec3(0.0), 1.0 - n * n)));
    return max(max(gridCover(cut.x, wCut.x) * keep.x, gridCover(cut.y, wCut.y) * keep.y),
               gridCover(cut.z, wCut.z) * keep.z);
  }
  if (kind < 1.5) return max(gridCover(flat2.x, wFlat.x), gridCover(flat2.y, wFlat.y));
  return max(gridCover(around, wAround), gridCover(along, wAlong));
}

// Where the surface turns away from the view: its outline, drawn as a line of the same width.
float gridOutline() {
  vec3 toEye = isOrthographic ? vec3(0.0, 0.0, 1.0) : normalize(-vGridView);
  float facing = abs(dot(normalize(vGridViewNormal), toEye));
  float d = facing / max(fwidth(facing), 1e-6);
  return 1.0 - smoothstep(0.5 * gridWidth - 0.5, 0.5 * gridWidth + 0.5, d);
}`;

/** The three passes of a body in the surface grid look, in the order of the geometry's groups. */
export type GridMaterials = { front: Material; behind: Material; seeThrough: Material };

/**
 * The materials of a body drawn in the surface grid look: its faces' styles from `styles`, which
 * hide faces as in any other look, their surfaces from `frames` and their highlight colours from
 * `tints`. The colours and sizes are the `uniforms` every body shares.
 */
export function gridMaterials(
  styles: () => StyleTexture,
  frames: SurfaceFrames,
  tints: GridTints,
  uniforms: GridUniforms,
  background: () => string,
  /** Brings `frames` and `tints` up to date with the body's faces; run before each draw. */
  refresh: () => void,
): GridMaterials {
  const front = new MeshBasicMaterial({
    side: DoubleSide,
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });
  const behind = new MeshBasicMaterial({
    side: DoubleSide,
    transparent: true,
    depthWrite: false,
    depthFunc: GreaterDepth,
  });
  const seeThrough = new MeshBasicMaterial({
    side: DoubleSide,
    transparent: true,
    depthWrite: false,
  });
  for (const [material, pass] of [
    [front, 'front'],
    [behind, 'behind'],
    [seeThrough, 'seeThrough'],
  ] as const) {
    useStyleTexture(material, styles, background, 'all');
    const styled = material.onBeforeCompile;
    const styledRender = material.onBeforeRender;
    const table = { value: frames.texture };
    const tintTable = { value: tints.texture };
    material.customProgramCacheKey = () => `surface grid ${pass}`;
    material.onBeforeCompile = (shader, renderer) => {
      styled.call(material, shader, renderer);
      Object.assign(shader.uniforms, uniforms, { gridFrames: table, gridTints: tintTable });
      shader.vertexShader = shader.vertexShader
        .replace('#include <common>', `#include <common>\n${VERTEX_PARS}`)
        .replace('#include <begin_vertex>', `#include <begin_vertex>\n${VERTEX_BEGIN}`)
        .replace(
          '#include <project_vertex>',
          '#include <project_vertex>\nvGridView = mvPosition.xyz;',
        );
      shader.fragmentShader = shader.fragmentShader
        .replace('#include <common>', `#include <common>\n${FRAGMENT_PARS}`)
        .replace(
          '#include <dithering_fragment>',
          `#include <dithering_fragment>
// The face's opacity; a face drawn as background counts as opaque.
float gridOpacity = styleMode < 0.5 ? vStyle.a : 1.0;
${GRID_PASSES[pass]}`,
        );
    };
    material.onBeforeRender = (...args) => {
      styledRender.apply(material, args);
      refresh();
      table.value = frames.texture;
      tintTable.value = tints.texture;
    };
  }
  return { front, behind, seeThrough };
}

/** Each pass's fragment code, after Three.js's own output: so in the output's colour space. */
const GRID_PASSES = {
  // On a transparent background the colour is premultiplied by its coverage, as the canvas takes it.
  front: `if (gridOpacity < 1.0) discard;
float gridInkCover = max(gridLines(), gridOutline());
float gridAlpha = mix(gridPaperAlpha, 1.0, gridInkCover);
vec3 gridColor = gridPaperAlpha > 0.5 ? mix(gridPaper, gridLineInk(), gridInkCover) : gridLineInk();
gridColor = linearToOutputTexel(vec4(gridColor, 1.0)).rgb;
gl_FragColor = vec4(gridColor * (gridPaperAlpha > 0.5 ? 1.0 : gridAlpha), gridAlpha);`,
  behind: `float gridInkCover = gridLines() * gridDim * gridOpacity;
if (gridInkCover < 0.004) discard;
gl_FragColor = vec4(linearToOutputTexel(vec4(gridLineInk(), 1.0)).rgb, gridInkCover);`,
  seeThrough: `if (gridOpacity >= 1.0) discard;
float gridInkCover = max(gridLines(), gridOutline()) * gridOpacity;
if (gridInkCover < 0.004) discard;
gl_FragColor = vec4(linearToOutputTexel(vec4(gridLineInk(), 1.0)).rgb, gridInkCover);`,
} as const;
