// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// CAD edges (DESIGN.md §7.4): each segment of an edge's polyline is an instanced quad that the
// vertex shader turns to face the screen, so its width is in CSS pixels. A depth offset of two pixels puts
// lines on the surface. Hidden edges use a second draw with the opposite depth test. Contours use
// these same quads, with extra depth lift for the curved surface next to a silhouette. Marks,
// curves on faces that bound nothing, are drawn with the edges, dashed, and so are the circles at
// a thread's ends.

import {
  BufferGeometry,
  Color,
  DoubleSide,
  DynamicDrawUsage,
  Float32BufferAttribute,
  GreaterDepth,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  LessEqualDepth,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  OrthographicCamera,
  type PerspectiveCamera,
  ShaderMaterial,
  Vector2,
  Vector3,
} from 'three';
import { look } from '../core/look.ts';
import type { BodyChanges, EdgeLine } from '../kernel/mesh.ts';
import { SCAN_FRAGMENT_PARS, type ScanUniforms } from './scan.ts';

const VERTEX = `
#include <clipping_planes_pars_vertex>
attribute vec3 instanceStart;
attribute vec3 instanceEnd;
// On a mark, how far along it the segment starts, in mm; -1 on an edge.
attribute float instanceMark;
#ifdef CONTOUR_DEPTH
attribute float instanceFace;
uniform float sceneDepthOn;
varying float vFace;
varying float vViewZ;
varying float vDiameter;
#endif
uniform vec2 resolution;
uniform float width;
uniform float depthOffset;
uniform float contourRadius;
// How far along its mark this point is, in device pixels; negative on an edge.
varying float vMark;
void main() {
  vec4 a = projectionMatrix * modelViewMatrix * vec4(instanceStart, 1.0);
  vec4 b = projectionMatrix * modelViewMatrix * vec4(instanceEnd, 1.0);
  vec4 p = position.x < 0.5 ? a : b;
  // Where this end is in view space, for the section planes.
  vec4 mvPosition = modelViewMatrix * vec4(position.x < 0.5 ? instanceStart : instanceEnd, 1.0);
  #include <clipping_planes_vertex>
  vec2 half_size = resolution * 0.5;
  vec2 sa = a.xy / a.w * half_size;
  vec2 sb = b.xy / b.w * half_size;
  vec2 along = sb - sa;
  vec2 dir = length(along) > 1e-6 ? normalize(along) : vec2(1.0, 0.0);
  vec2 normal = vec2(-dir.y, dir.x);
  float mm = length((modelViewMatrix * vec4(instanceEnd - instanceStart, 0.0)).xyz);
  float pixelsPerMm = mm > 1e-9 ? length(along) / mm : 0.0;
#ifdef CONTOUR_DEPTH
  vFace = instanceFace;
#endif
  vMark = instanceMark < 0.0
    ? -1.0
    : instanceMark * pixelsPerMm + (position.x < 0.5 ? 0.0 : length(along));
  float diameter = all(equal(instanceStart, instanceEnd)) ? max(4.0, width) : width;
  vec2 offset = (normal * position.y + dir * (position.x < 0.5 ? -1.0 : 1.0)) * diameter * 0.5;
  p.xy += offset / half_size * p.w;
  // Under perspective, a fixed clip-space bias moves far edges much further in world space.
  // Lift by two device pixels of world depth at this vertex, plus four depth-buffer steps.
  float bias = depthOffset;
  if (projectionMatrix[2][3] < -0.5) {
    float depth = max(-mvPosition.z, 1e-5);
    float mm = 4.0 * depth / (projectionMatrix[1][1] * resolution.y);
    bias = max(abs(projectionMatrix[3][2]) * mm / (depth * depth), 8.0 / 16777216.0);
  }
#ifdef CONTOUR_DEPTH
  vViewZ = mvPosition.z;
  vDiameter = diameter;
#endif
  if (contourRadius > 0.0
#ifdef CONTOUR_DEPTH
      && sceneDepthOn > 0.5
#endif
  ) {
    // At a tangent the nearby curved surface is closer than the centre of this quad.
    // Lift by the sagitta over half its width so both halves pass the face depth test.
    float mmPerPixel = projectionMatrix[2][3] < -0.5
      ? 2.0 * max(-mvPosition.z, 1e-5) / (projectionMatrix[1][1] * resolution.y)
      : 2.0 / (projectionMatrix[1][1] * resolution.y);
    float lift = sqrt(2.0 * contourRadius * diameter * 0.5 * mmPerPixel) + 2.0 * mmPerPixel;
    if (projectionMatrix[2][3] < -0.5) {
      float depth = max(-mvPosition.z, 1e-5);
      lift = min(lift, depth * 0.5);
      bias += abs(projectionMatrix[3][2]) * lift / (depth * (depth - lift));
    } else {
      bias += abs(projectionMatrix[2][2]) * lift;
    }
  }
  p.z -= bias * p.w;
  gl_Position = p;
}`;

const FRAGMENT = `
#include <clipping_planes_pars_fragment>
uniform vec3 color;
uniform float opacity;
uniform float width;
uniform vec2 resolution;
#ifdef CONTOUR_DEPTH
uniform vec2 faceBase;
uniform sampler2D sceneIds;
uniform sampler2D sceneDepth;
// 0 when the view is larger than a texture can be: the fixed-function depth test applies.
uniform float sceneDepthOn;
uniform mat4 contourProjection;
#define projectionMatrix contourProjection
uniform float depthOffset;
uniform float contourRadius;
varying float vFace;
varying float vViewZ;
varying float vDiameter;
#endif
varying float vMark;
void main() {
  #include <clipping_planes_fragment>
#ifdef CONTOUR_DEPTH
  if (sceneDepthOn > 0.5) {
  vec2 uv = gl_FragCoord.xy / resolution;
  vec4 bytes = floor(texture2D(sceneIds, uv) * 255.0 + 0.5);
  float low = faceBase.x + vFace;
  vec2 id = vec2(mod(low, 65536.0), faceBase.y + floor(low / 65536.0));
  vec2 frontId = vec2(bytes.x + 256.0 * bytes.y, bytes.z + 256.0 * bytes.w);
  bool perspective = projectionMatrix[2][3] < -0.5;
  float bias = depthOffset;
  if (perspective) {
    float depth = max(-vViewZ, 1e-5);
    float mm = 4.0 * depth / (projectionMatrix[1][1] * resolution.y);
    bias = max(abs(projectionMatrix[3][2]) * mm / (depth * depth), 8.0 / 16777216.0);
  }
  if (all(equal(id, frontId))) {
    float mmPerPixel = perspective
      ? 2.0 * max(-vViewZ, 1e-5) / (projectionMatrix[1][1] * resolution.y)
      : 2.0 / (projectionMatrix[1][1] * resolution.y);
    float lift = sqrt(2.0 * contourRadius * vDiameter * 0.5 * mmPerPixel) + 2.0 * mmPerPixel;
    if (perspective) {
      float depth = max(-vViewZ, 1e-5);
      lift = min(lift, depth * 0.5);
      bias += abs(projectionMatrix[3][2]) * lift / (depth * (depth - lift));
    } else {
      bias += abs(projectionMatrix[2][2]) * lift;
    }
  }
  // Use the original line depth, not the lifted quad's depth: under perspective the
  // vertex lift is interpolated in screen space, while varyings use perspective interpolation.
  float clipZ = projectionMatrix[2][2] * vViewZ + projectionMatrix[3][2];
  float clipW = projectionMatrix[2][3] * vViewZ + projectionMatrix[3][3];
  float originalDepth = 0.5 * clipZ / clipW + 0.5;
  if (texture2D(sceneDepth, uv).r < originalDepth - 0.5 * bias - 1.0 / 16777216.0) discard;
  }
#endif
  // A mark's dashes and gaps are the look's, in line widths.
  if (vMark >= 0.0 && mod(vMark, ${(look.dash + look.gap).toFixed(1)} * width) > ${look.dash.toFixed(1)} * width) discard;
  gl_FragColor = vec4(color, opacity);
  // The colour uniform is linear; write it in the output colour space, as Three.js materials do.
  #include <colorspace_fragment>
}`;

/** The edges a scan draws: only in its band, fading out with it (`scan.ts`). */
const SCAN_FRAGMENT = FRAGMENT.replace(
  'varying float vMark;',
  `varying float vMark;\n${SCAN_FRAGMENT_PARS}`,
)
  .replace(
    'void main() {',
    'void main() {\n  float band = scanBand();\n  if (band <= 0.001) discard;',
  )
  .replace('gl_FragColor = vec4(color, opacity);', 'gl_FragColor = vec4(color, opacity * band);');

/** The default colour of CAD edges, from the look that golf_render's images use too. */
export const EDGE_COLOR: string = look.edge;

/** How strongly edges behind surfaces are drawn. */
export const HIDDEN_EDGE_OPACITY = 0.3;

/** One body's edges: one geometry, drawn by a mesh per instance. */
export class EdgeLayer {
  readonly geometry = new InstancedBufferGeometry();
  private points: BodyChanges['points'];
  private readonly lines = new Map<string, EdgeLine>();
  private capacity = 0;
  private hasFaces = false;

  constructor() {
    // A quad: x 0 at the start, 1 at the end; y is the side.
    this.geometry.setAttribute(
      'position',
      new Float32BufferAttribute([0, -1, 0, 1, -1, 0, 1, 1, 0, 0, 1, 0], 3),
    );
    this.geometry.setIndex([0, 1, 2, 0, 2, 3]);
  }

  /** Takes a body's edge changes; the segment buffers are written again. */
  apply(changes: BodyChanges): void {
    if (changes.whole || changes.points) this.points = changes.points;
    if (changes.whole) {
      this.lines.clear();
    }
    for (const id of changes.removedEdges) {
      this.lines.delete(id);
    }
    for (const line of changes.edges) {
      this.lines.set(line.id, line);
    }
    this.write();
  }

  /** A layer of only the edges with these ids, or of the records these ids name, as they are now. */
  subset(ids: ReadonlySet<string>): EdgeLayer {
    const layer = new EdgeLayer();
    for (const [id, line] of this.lines) {
      if (ids.has(line.record ?? id)) {
        layer.lines.set(id, line);
      }
    }
    layer.points = this.points?.filter((point) => ids.has(point.id));
    layer.write();
    return layer;
  }

  /** A layer without these edges and their points. Used only for instances with highlights. */
  excluding(ids: ReadonlySet<string>): EdgeLayer {
    const layer = new EdgeLayer();
    for (const [id, line] of this.lines) {
      if (!ids.has(line.record ?? id)) layer.lines.set(id, line);
    }
    layer.points = this.points?.filter((point) => !ids.has(point.id));
    layer.write();
    return layer;
  }

  /** Makes flat-ended cylinders along the original CAD segments, without resampling them. */
  tube(ids: ReadonlySet<string>, radius: number): Mesh<BufferGeometry, MeshBasicMaterial> | null {
    const positions: number[] = [];
    const triangles: number[] = [];
    const sides = 10;
    for (const [id, line] of this.lines) {
      if (!ids.has(line.record ?? id)) continue;
      const points = line.points;
      for (let i = 0; i + 5 < points.length; i += 3) {
        const a = new Vector3(points[i], points[i + 1], points[i + 2]);
        const b = new Vector3(points[i + 3], points[i + 4], points[i + 5]);
        const tangent = b.clone().sub(a);
        if (tangent.lengthSq() < 1e-20) continue;
        tangent.normalize();
        const u = new Vector3(0, 0, Math.abs(tangent.z) < 0.9 ? 1 : 0);
        if (u.lengthSq() === 0) u.set(0, 1, 0);
        u.cross(tangent).normalize();
        const v = new Vector3().crossVectors(tangent, u);
        const start = positions.length / 3;
        for (const center of [a, b]) {
          for (let k = 0; k < sides; k++) {
            const angle = (k * 2 * Math.PI) / sides;
            positions.push(
              center.x + radius * (u.x * Math.cos(angle) + v.x * Math.sin(angle)),
              center.y + radius * (u.y * Math.cos(angle) + v.y * Math.sin(angle)),
              center.z + radius * (u.z * Math.cos(angle) + v.z * Math.sin(angle)),
            );
          }
        }
        for (let k = 0; k < sides; k++) {
          const next = (k + 1) % sides;
          triangles.push(
            start + k,
            start + sides + k,
            start + sides + next,
            start + k,
            start + sides + next,
            start + next,
          );
        }
        // The end rings are planar; the double-sided caps also cover sharp joins.
        for (let k = 1; k < sides - 1; k++) {
          triangles.push(start, start + k + 1, start + k);
          triangles.push(start + sides, start + sides + k, start + sides + k + 1);
        }
      }
    }
    if (!triangles.length) return null;
    const geometry = new BufferGeometry();
    geometry.setAttribute('position', new Float32BufferAttribute(positions, 3));
    geometry.setIndex(triangles);
    const mesh = new Mesh(geometry, new MeshBasicMaterial({ side: DoubleSide }));
    mesh.matrixAutoUpdate = false;
    mesh.frustumCulled = false;
    return mesh;
  }

  /** Draws these loose segments, start and end points in turn, in place of any lines. */
  setSegments(starts: Float32Array, ends: Float32Array, faces?: Float32Array): void {
    this.lines.clear();
    const segments = starts.length / 3;
    this.upload(starts, ends, segments, new Float32Array(segments).fill(-1), faces);
  }

  /** Writes the segment buffers from the lines. */
  private write(): void {
    let segments = this.points?.length ?? 0;
    for (const line of this.lines.values()) {
      segments += line.points.length / 3 - 1;
    }
    const starts = new Float32Array(segments * 3);
    const ends = new Float32Array(segments * 3);
    const marks = new Float32Array(segments).fill(-1);
    let at = 0;
    for (const line of this.lines.values()) {
      const n = line.points.length / 3 - 1;
      starts.set(line.points.subarray(0, n * 3), at * 3);
      ends.set(line.points.subarray(3), at * 3);
      if (line.face !== undefined) {
        let along = 0;
        for (let i = 0; i < n; i++) {
          marks[at + i] = along;
          const p = line.points;
          along += Math.hypot(
            p[i * 3 + 3] - p[i * 3],
            p[i * 3 + 4] - p[i * 3 + 1],
            p[i * 3 + 5] - p[i * 3 + 2],
          );
        }
      }
      at += n;
    }
    for (const p of this.points ?? []) {
      starts.set(p.position, at * 3);
      ends.set(p.position, at * 3);
      at++;
    }
    this.upload(starts, ends, segments, marks);
  }

  /** `marks`: for each segment of a mark, how far along it the segment starts; -1 for an edge. */
  private upload(
    starts: Float32Array,
    ends: Float32Array,
    segments: number,
    marks: Float32Array,
    faces?: Float32Array,
  ): void {
    if (faces) this.hasFaces = true;
    if (segments > this.capacity || !this.capacity) {
      // Dispose while the old attributes are still attached. Grow geometrically for moving views.
      if (this.capacity) this.geometry.dispose();
      this.capacity = Math.max(segments, Math.ceil(this.capacity * 1.5), 1);
      this.geometry.setAttribute(
        'instanceStart',
        new InstancedBufferAttribute(new Float32Array(this.capacity * 3), 3).setUsage(
          DynamicDrawUsage,
        ),
      );
      this.geometry.setAttribute(
        'instanceEnd',
        new InstancedBufferAttribute(new Float32Array(this.capacity * 3), 3).setUsage(
          DynamicDrawUsage,
        ),
      );
      this.geometry.setAttribute(
        'instanceMark',
        new InstancedBufferAttribute(new Float32Array(this.capacity), 1).setUsage(DynamicDrawUsage),
      );
      if (this.hasFaces)
        this.geometry.setAttribute(
          'instanceFace',
          new InstancedBufferAttribute(new Float32Array(this.capacity), 1).setUsage(
            DynamicDrawUsage,
          ),
        );
    }
    for (const [name, data] of [
      ['instanceStart', starts],
      ['instanceEnd', ends],
      ['instanceMark', marks],
    ] as const) {
      const attribute = this.geometry.getAttribute(name) as InstancedBufferAttribute;
      (attribute.array as Float32Array).set(data);
      if (data.length) attribute.addUpdateRange(0, data.length);
      attribute.needsUpdate = true;
    }
    if (faces) {
      const attribute = this.geometry.getAttribute('instanceFace') as InstancedBufferAttribute;
      (attribute.array as Float32Array).set(faces);
      if (faces.length) attribute.addUpdateRange(0, faces.length);
      attribute.needsUpdate = true;
    }
    this.geometry.instanceCount = segments;
  }

  /** A mesh that draws these edges; `hidden` draws only the parts behind surfaces. */
  mesh(hidden = false): Mesh<InstancedBufferGeometry, ShaderMaterial> {
    const material = new ShaderMaterial({
      vertexShader: VERTEX,
      fragmentShader: FRAGMENT,
      uniforms: {
        resolution: { value: new Vector2(1, 1) },
        width: { value: 1 },
        depthOffset: { value: 0 },
        contourRadius: { value: 0 },
        faceBase: { value: new Vector2() },
        sceneIds: { value: null },
        sceneDepth: { value: null },
        sceneDepthOn: { value: 1 },
        contourProjection: { value: new Matrix4() },
        color: { value: new Color(EDGE_COLOR) },
        opacity: { value: hidden ? HIDDEN_EDGE_OPACITY : 1 },
      },
      // The renderer's section planes cut the edges as they cut the surfaces.
      clipping: true,
      depthFunc: hidden ? GreaterDepth : LessEqualDepth,
      depthWrite: !hidden,
      transparent: hidden,
    });
    const mesh = new Mesh(this.geometry, material);
    mesh.frustumCulled = false;
    mesh.matrixAutoUpdate = false;
    mesh.renderOrder = hidden ? 2 : 1;
    return mesh;
  }

  /**
   * A mesh that draws these edges in a scan's band, in `color`, over everything when `front`. Its
   * width and resolution are set as for `mesh`.
   */
  scanMesh(
    scan: ScanUniforms,
    color: string,
    front: boolean,
  ): Mesh<InstancedBufferGeometry, ShaderMaterial> {
    const material = new ShaderMaterial({
      vertexShader: VERTEX,
      fragmentShader: SCAN_FRAGMENT,
      uniforms: {
        resolution: { value: new Vector2(1, 1) },
        width: { value: 1 },
        depthOffset: { value: 0 },
        color: { value: new Color(color) },
        opacity: { value: 1 },
        ...scan,
      },
      clipping: true,
      depthTest: !front,
      depthWrite: false,
      transparent: true,
    });
    const mesh = new Mesh(this.geometry, material);
    mesh.frustumCulled = false;
    mesh.matrixAutoUpdate = false;
    mesh.renderOrder = 30;
    return mesh;
  }

  dispose(): void {
    this.geometry.dispose();
  }
}

/** Sets an edge mesh's width (CSS pixels), colour and the canvas's size in device pixels. */
export function setEdgeStyle(
  mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>,
  style: {
    width?: number;
    color?: string;
    opacity?: number;
    pixelRatio?: number;
    resolution?: [number, number];
  },
): void {
  const u = mesh.material.uniforms;
  if (style.width !== undefined) {
    u.width.value = style.width * (style.pixelRatio ?? 1);
  }
  if (style.color) {
    u.color.value.set(style.color);
  }
  if (style.opacity !== undefined) {
    u.opacity.value = Math.max(0, Math.min(1, style.opacity));
    mesh.material.transparent = style.opacity < 1;
    mesh.material.depthWrite = style.opacity >= 1;
  }
  if (style.resolution) {
    u.resolution.value.set(style.resolution[0], style.resolution[1]);
  }
}

/** How far edges are drawn in front of their faces, in device pixels at the current zoom. */
const EDGE_DEPTH_PIXELS = 2;
/** And at least this many steps of a 24-bit depth buffer, so edges never fight their faces. */
const EDGE_DEPTH_STEPS = 4;

/**
 * The edge shader's depth offset, in clip space, for an orthographic `camera` drawing `pixels`
 * device pixels high. It is a distance on the screen, as Cinema's depth margin is
 * (`DEPTH_RASTER_MARGIN_PIXELS`), not a share of the depth range: a share of the range is a fixed
 * distance in mm, which lets edges behind a surface show through it over more pixels the nearer
 * the view, as at a corner whose hidden edge runs just behind the top face.
 */
export function edgeDepthOffset(
  camera: OrthographicCamera | PerspectiveCamera,
  pixels: number,
): number {
  if (!(camera instanceof OrthographicCamera)) return 0; // The shader computes the bias at each vertex.
  const span = camera.far - camera.near;
  if (!(span > 0)) {
    return 0;
  }
  const mmPerPixel = (camera.top - camera.bottom) / camera.zoom / Math.max(pixels, 1);
  const mm = Math.max(EDGE_DEPTH_PIXELS * mmPerPixel, EDGE_DEPTH_STEPS * span * 2 ** -24);
  // Clip-space depth runs over 2 across the range.
  return (2 * mm) / span;
}
