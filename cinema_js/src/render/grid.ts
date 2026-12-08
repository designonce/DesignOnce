// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ground grid (the `grid` option): one triangle over the whole view, whose shader finds where
// each pixel's view ray meets the ground plane, as Cinema's native grid does. It draws after the
// opaque surfaces and before the see-through ones, tests depth and writes none. The live view alone
// draws it: captures, outline masks and picks leave it out, and framing never sees it.

import {
  BufferGeometry,
  Color,
  Float32BufferAttribute,
  Matrix4,
  Mesh,
  type OrthographicCamera,
  PerspectiveCamera,
  ShaderMaterial,
  Vector2,
  Vector3,
} from 'three';
import type { CameraState } from '../core/camera.ts';
import {
  GRID_LINE_CSS_PX,
  GRID_MAJOR_COLOR,
  GRID_MAJOR_CSS_PX,
  GRID_MAJOR_EVERY,
  GRID_MAJOR_OPACITY,
  GRID_MINOR_COLOR,
  GRID_MINOR_OPACITY,
  gridPlane,
  gridSpacing,
} from '../core/grid.ts';

/** The grid's draw order: first of Three.js's transparent pass, after every opaque object. */
export const GRID_ORDER = -1;

const vertexShader = /* glsl */ `
void main() {
  gl_Position = vec4(position.xy, 0.0, 1.0);
}
`;

// Adapted from bevy_dev_tools 0.20.0's infinite_grid.wesl (Copyright Bevy Contributors,
// MIT OR Apache-2.0), through Cinema's native grid shader: the ray and plane meeting, lines from
// derivatives, the distance and grazing fades. WebGL's clip depth runs from -1 at the near plane
// to 1 at the far one; a hit past either is clamped to it, so it stays in front of or behind every
// model.
const fragmentShader = /* glsl */ `
uniform mat4 worldFromClip;
uniform mat4 clipFromWorld;
uniform vec2 viewport;
uniform vec3 target;
uniform vec3 direction;
uniform float eyeDistance;
uniform vec3 eye;
uniform vec3 normal;
uniform vec3 axisU;
uniform vec3 axisV;
uniform float spacing;
uniform float viewHeight;
uniform vec2 widths;
uniform vec3 uColor;
uniform vec3 vColor;
uniform vec3 minorColor;
uniform vec3 majorColor;
uniform float minorOpacity;
uniform float majorOpacity;
uniform float majorEvery;

const float MIN_SCALE = 0.000001;

float lineDistance(vec2 coord, vec2 derivative) {
  return min(abs(fract(coord.x - 0.5) - 0.5) / derivative.x,
             abs(fract(coord.y - 0.5) - 0.5) / derivative.y);
}

void main() {
  vec2 ndc = gl_FragCoord.xy / viewport * 2.0 - 1.0;
  vec4 nearH = worldFromClip * vec4(ndc, -1.0, 1.0);
  vec4 farH = worldFromClip * vec4(ndc, 1.0, 1.0);
  vec3 nearP = nearH.xyz / nearH.w;
  vec3 farP = farH.xyz / farH.w;
  bool perspective = eyeDistance > 0.0;
  vec3 origin = perspective ? eye : nearP;
  vec3 ray = normalize(farP - nearP);
  float divisor = dot(ray, normal);
  // The plane goes through world zero.
  float t = -dot(origin, normal) / divisor;
  vec3 hit = origin + ray * t;
  vec4 clip = clipFromWorld * vec4(hit, 1.0);

  vec2 coord = vec2(dot(hit, axisU), dot(hit, axisV)) / spacing;
  vec2 derivative = max(fwidth(coord), vec2(MIN_SCALE));
  float minor = lineDistance(coord, derivative);
  vec2 majorCoord = coord / majorEvery;
  float major = lineDistance(majorCoord, max(fwidth(majorCoord), vec2(MIN_SCALE)));
  float uAxis = 1.0 - clamp(abs(coord.y) / derivative.y / widths.y, 0.0, 1.0);
  float vAxis = 1.0 - clamp(abs(coord.x) / derivative.x / widths.y, 0.0, 1.0);
  float axis = max(uAxis, vAxis);
  float majorAlpha = (1.0 - clamp(major / widths.y, 0.0, 1.0)) * (1.0 - axis);
  float minorAlpha = (1.0 - clamp(minor / widths.x, 0.0, 1.0)) * (1.0 - axis) * (1.0 - majorAlpha);

  vec3 foot = target - normal * dot(target, normal);
  float depth = eyeDistance + dot(hit - target, direction);
  float localHeight = perspective
    ? viewHeight * max(depth, 0.0) / max(eyeDistance, MIN_SCALE)
    : viewHeight;
  float q = distance(hit, foot) / max(localHeight, MIN_SCALE);
  float distanceFade = 1.0 - smoothstep(1.0, 2.0, q);
  float angleFade = smoothstep(0.0, 0.05, abs(dot(perspective ? ray : direction, normal)));
  float weighted = axis + majorAlpha * majorOpacity + minorAlpha * minorOpacity;
  float opacity = weighted * distanceFade * angleFade;
  if (abs(divisor) < 0.00001 || (perspective && t <= 0.0) || clip.w <= 0.0 || opacity <= 0.0) {
    discard;
  }
  vec3 axisColor = (uColor * uAxis + vColor * vAxis) / max(uAxis + vAxis, MIN_SCALE);
  vec3 color = (axisColor * axis + majorColor * majorAlpha * majorOpacity
    + minorColor * minorAlpha * minorOpacity) / max(weighted, MIN_SCALE);
  gl_FragColor = vec4(color, opacity);
  gl_FragDepth = clamp(clip.z / clip.w * 0.5 + 0.5, 0.0, 1.0);
}
`;

/** The ground grid of a scene. */
export class Grid {
  readonly mesh: Mesh<BufferGeometry, ShaderMaterial>;
  /** Whether the grid is on: it is drawn only while on and the view has a size. */
  on = false;
  private upAxis: 'z' | 'y' = 'z';

  constructor() {
    const geometry = new BufferGeometry();
    // One triangle that covers clip space.
    geometry.setAttribute(
      'position',
      new Float32BufferAttribute([-1, -1, 0, 3, -1, 0, -1, 3, 0], 3),
    );
    const material = new ShaderMaterial({
      name: 'cinema grid',
      vertexShader,
      fragmentShader,
      transparent: true,
      depthWrite: false,
      depthTest: true,
      uniforms: {
        worldFromClip: { value: new Matrix4() },
        clipFromWorld: { value: new Matrix4() },
        viewport: { value: new Vector2(1, 1) },
        target: { value: new Vector3() },
        direction: { value: new Vector3(0, 0, -1) },
        eyeDistance: { value: 0 },
        eye: { value: new Vector3() },
        normal: { value: new Vector3(0, 0, 1) },
        axisU: { value: new Vector3(1, 0, 0) },
        axisV: { value: new Vector3(0, 1, 0) },
        spacing: { value: 1 },
        viewHeight: { value: 1 },
        widths: { value: new Vector2(1, 1.5) },
        uColor: { value: new Vector3() },
        vColor: { value: new Vector3() },
        minorColor: { value: srgbOf(GRID_MINOR_COLOR) },
        majorColor: { value: srgbOf(GRID_MAJOR_COLOR) },
        minorOpacity: { value: GRID_MINOR_OPACITY },
        majorOpacity: { value: GRID_MAJOR_OPACITY },
        majorEvery: { value: GRID_MAJOR_EVERY },
      },
    });
    this.mesh = new Mesh(geometry, material);
    this.mesh.name = 'cinema grid';
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = GRID_ORDER;
    this.mesh.visible = false;
    this.setUpAxis('z');
  }

  /** Sets the up axis, which chooses the ground plane. */
  setUpAxis(upAxis: 'z' | 'y'): void {
    this.upAxis = upAxis;
    const plane = gridPlane(upAxis);
    const u = this.mesh.material.uniforms;
    u.normal.value.set(...plane.normal);
    u.axisU.value.set(...plane.u);
    u.axisV.value.set(...plane.v);
    u.uColor.value.copy(srgbOf(plane.uColor));
    u.vColor.value.copy(srgbOf(plane.vColor));
  }

  /** The up axis that chose the plane. */
  get axis(): 'z' | 'y' {
    return this.upAxis;
  }

  /**
   * Sets the grid for a picture with `camera`, `state`, `width` × `height` CSS px and `ratio`
   * device px a CSS px; shows it when it is on and has a spacing.
   */
  update(
    camera: OrthographicCamera | PerspectiveCamera,
    state: CameraState,
    width: number,
    height: number,
    ratio: number,
  ): void {
    const spacing = this.on ? gridSpacing(state.height, height) : null;
    this.mesh.visible = spacing !== null;
    if (spacing === null) return;
    const u = this.mesh.material.uniforms;
    camera.updateMatrixWorld();
    u.worldFromClip.value.multiplyMatrices(camera.matrixWorld, camera.projectionMatrixInverse);
    u.clipFromWorld.value.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    u.viewport.value.set(Math.round(width * ratio), Math.round(height * ratio));
    u.target.value.set(...state.target);
    u.direction.value.set(...state.direction).normalize();
    const perspective = camera instanceof PerspectiveCamera;
    u.eyeDistance.value = perspective ? camera.position.distanceTo(u.target.value) : 0;
    u.eye.value.setFromMatrixPosition(camera.matrixWorld);
    u.spacing.value = spacing;
    u.viewHeight.value = state.height;
    u.widths.value.set(GRID_LINE_CSS_PX * ratio, GRID_MAJOR_CSS_PX * ratio);
  }

  dispose(): void {
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
  }
}

/** A colour's sRGB values, which the canvas holds: the grid is not lit, and blends as they are. */
function srgbOf(hex: string): Vector3 {
  const c = new Color(hex);
  const out = { r: 0, g: 0, b: 0 };
  c.getRGB(out, 'srgb');
  return new Vector3(out.r, out.g, out.b);
}
