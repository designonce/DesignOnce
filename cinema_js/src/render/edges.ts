// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// CAD edges (DESIGN.md §7.4): each segment of an edge's polyline is an instanced quad that the
// vertex shader turns to face the screen, so its width is in CSS pixels. A depth offset of two pixels puts
// lines on the surface. Hidden edges use a second draw with the opposite depth test. Marks, curves
// on faces that bound nothing, are drawn with the edges, dashed.

import {
  Color,
  Float32BufferAttribute,
  GreaterDepth,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  LessEqualDepth,
  Mesh,
  OrthographicCamera,
  type PerspectiveCamera,
  ShaderMaterial,
  Vector2,
} from 'three';
import { look } from '../core/look.ts';
import type { BodyChanges, EdgeLine } from '../kernel/mesh.ts';

const VERTEX = `
#include <clipping_planes_pars_vertex>
attribute vec3 instanceStart;
attribute vec3 instanceEnd;
// On a mark, how far along it the segment starts, in mm; -1 on an edge.
attribute float instanceMark;
uniform vec2 resolution;
uniform float width;
uniform float depthOffset;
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
  p.z -= bias * p.w;
  gl_Position = p;
}`;

const FRAGMENT = `
#include <clipping_planes_pars_fragment>
uniform vec3 color;
uniform float opacity;
uniform float width;
varying float vMark;
void main() {
  #include <clipping_planes_fragment>
  // A mark's dashes and gaps are the look's, in line widths.
  if (vMark >= 0.0 && mod(vMark, ${(look.dash + look.gap).toFixed(1)} * width) > ${look.dash.toFixed(1)} * width) discard;
  gl_FragColor = vec4(color, opacity);
}`;

/** The default colour of CAD edges, from the look that golf_render's images use too. */
export const EDGE_COLOR: string = look.edge;

/** One body's edges: one geometry, drawn by a mesh per instance. */
export class EdgeLayer {
  readonly geometry = new InstancedBufferGeometry();
  private points: BodyChanges['points'];
  private readonly lines = new Map<string, EdgeLine>();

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

  /** A layer of only the edges with these ids, as they are now. */
  subset(ids: ReadonlySet<string>): EdgeLayer {
    const layer = new EdgeLayer();
    for (const [id, line] of this.lines) {
      if (ids.has(id)) {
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
      if (!ids.has(id)) layer.lines.set(id, line);
    }
    layer.points = this.points?.filter((point) => !ids.has(point.id));
    layer.write();
    return layer;
  }

  /** Draws these loose segments, start and end points in turn, in place of any lines. */
  setSegments(starts: Float32Array, ends: Float32Array): void {
    this.lines.clear();
    const segments = starts.length / 3;
    this.upload(starts, ends, segments, new Float32Array(segments).fill(-1));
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
  ): void {
    // Three.js frees the buffers of the attributes a geometry has when it is disposed, and never
    // those of attributes it no longer has: free the old ones before they are replaced.
    if (this.geometry.getAttribute('instanceStart')) this.geometry.dispose();
    this.geometry.setAttribute('instanceStart', new InstancedBufferAttribute(starts, 3));
    this.geometry.setAttribute('instanceEnd', new InstancedBufferAttribute(ends, 3));
    this.geometry.setAttribute('instanceMark', new InstancedBufferAttribute(marks, 1));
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
        color: { value: new Color(EDGE_COLOR) },
        opacity: { value: hidden ? 0.3 : 1 },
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

  dispose(): void {
    this.geometry.dispose();
  }
}

/** Sets an edge mesh's width (CSS pixels), colour and the canvas's size in device pixels. */
export function setEdgeStyle(
  mesh: Mesh<InstancedBufferGeometry, ShaderMaterial>,
  style: { width?: number; color?: string; pixelRatio?: number; resolution?: [number, number] },
): void {
  const u = mesh.material.uniforms;
  if (style.width !== undefined) {
    u.width.value = style.width * (style.pixelRatio ?? 1);
  }
  if (style.color) {
    u.color.value.set(style.color);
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
