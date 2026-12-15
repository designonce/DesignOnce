// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import * as THREE from 'three';
import { Line2 } from 'three/examples/jsm/lines/Line2.js';
import { LineGeometry } from 'three/examples/jsm/lines/LineGeometry.js';
import { LineMaterial } from 'three/examples/jsm/lines/LineMaterial.js';
import type { CameraState } from '../core/camera.ts';
import { pixelWorldSize, type Viewport } from '../core/projection.ts';
import {
  boxTriangles,
  inLine,
  type Point3,
  polygonTriangles,
  type Shape,
  type Triangles,
  tubeTriangles,
} from '../core/shapes.ts';
import { depthPasses } from './depth-rings.ts';

/** An arrowhead's length and width on screen, in CSS pixels, however far the camera is. */
const ARROW_LENGTH = 22;
const ARROW_WIDTH = 16;

/** After x-ray model edges (order 6.3) and the depth clear (4.99). */
export const FRONT_OVERLAY_ORDER = 7;

/**
 * How far `'model'` lines, points and arrowheads move towards the camera before their depth test,
 * as a fraction of the view's height at their depth: about 3 pixels in a 300 pixel view. A point or
 * line lying on a face then stays in front of it, and one 1% of the view behind a face is covered.
 */
export const MODEL_DEPTH_BIAS = 0.01;

/** Moves `material`'s vertices towards the camera by `MODEL_DEPTH_BIAS` before the depth test. */
export function biasDepth<M extends THREE.Material>(material: M): M {
  const bias = MODEL_DEPTH_BIAS.toFixed(4);
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader.replace(
      '#include <logdepthbuf_vertex>',
      `{
        // The view's height at this depth is 2 w / P[1][1] in perspective, 2 / P[1][1] otherwise.
        float shift = ${bias} * 2.0 / projectionMatrix[1][1];
        if (projectionMatrix[3][3] == 1.0) {
          gl_Position.z += projectionMatrix[2][2] * shift * gl_Position.w;
        } else {
          // Move along the ray to the eye, which keeps the point's place on screen.
          gl_Position.z = (gl_Position.z - projectionMatrix[3][2]) * (1.0 - shift) + projectionMatrix[3][2];
          gl_Position.xyw *= 1.0 - shift;
        }
      }
      #include <logdepthbuf_vertex>`,
    );
  };
  material.customProgramCacheKey = () => `model-depth-bias ${bias}`;
  return material;
}

/** What an object of the overlay does to keep its size in pixels for a view. */
type Fit = (viewport: Viewport, camera: THREE.Camera, state: CameraState) => void;

function pixelSize(
  viewport: Viewport,
  camera: THREE.Camera,
  state: CameraState,
  at: THREE.Vector3,
): number {
  const depth =
    state.projection === 'perspective' ? -at.clone().applyMatrix4(camera.matrixWorldInverse).z : 0;
  return pixelWorldSize(state, viewport, depth);
}

/**
 * Sizes every arrowhead under `root` to its pixels for `camera` drawing `viewport` CSS pixels,
 * and ends each arrowed line at its heads' bases. Called before each draw, as a head's size in
 * millimetres changes with the zoom.
 */
export function fitToPixels(
  root: THREE.Object3D,
  viewport: Viewport,
  camera: THREE.Camera,
  state: CameraState,
): void {
  camera.updateMatrixWorld();
  root.updateMatrixWorld();
  root.traverse((object) => (object.userData.fit as Fit | undefined)?.(viewport, camera, state));
}

/**
 * Ends `line` at the base of each arrowhead rather than its tip, so the line's rounded end never
 * shows past a tip. A line shorter than its heads ends at its middle.
 */
function stopAtHeads(line: Line2, points: Point3[], arrows: 'start' | 'end' | 'both'): void {
  const ends = [arrows !== 'end', arrows !== 'start'];
  const geometry = line.geometry as LineGeometry;
  const fit: Fit = (viewport, camera, state) => {
    const original = points.map((p) => new THREE.Vector3(...p));
    const trimmed = original.map((p) => p.clone());
    for (const [i, on] of ends.entries()) {
      if (!on) continue;
      // From the original points, so the second end's cut does not see the first's.
      const [tip, next] = i === 0 ? [0, 1] : [original.length - 1, original.length - 2];
      const at = original[tip].clone().applyMatrix4(line.matrixWorld);
      const along = new THREE.Vector3().subVectors(original[next], original[tip]);
      const length = along.length();
      const room = ends[0] && ends[1] && original.length === 2 ? length / 2 : length;
      const cut = Math.min(room, ARROW_LENGTH * pixelSize(viewport, camera, state, at));
      if (length > 0) trimmed[tip].addScaledVector(along, cut / length);
    }
    // LineGeometry stores consecutive points as interleaved start/end pairs. Keep the
    // buffer and its GPU allocation when the number of segments has not changed.
    const data = (geometry.getAttribute('instanceStart') as THREE.InterleavedBufferAttribute).data;
    if (data.array.length === (trimmed.length - 1) * 6) {
      for (let i = 0; i + 1 < trimmed.length; i++) {
        trimmed[i].toArray(data.array, i * 6);
        trimmed[i + 1].toArray(data.array, i * 6 + 3);
      }
      data.needsUpdate = true;
      geometry.computeBoundingBox();
      geometry.computeBoundingSphere();
    } else {
      geometry.setPositions(trimmed.flatMap((p) => [p.x, p.y, p.z]));
    }
  };
  line.userData.fit = fit;
}

/** Draws a group of overlay shapes. */
export function drawShapes(shapes: readonly Shape[], previous?: THREE.Group): THREE.Group {
  const group = new THREE.Group();
  const old = previous?.userData.materials as Map<string, THREE.Material> | undefined;
  const materials = new Map<string, THREE.Material>();
  group.userData.materials = materials;
  const material = <T extends THREE.Material>(key: string, create: () => T): T => {
    const value = (materials.get(key) ?? old?.get(key) ?? create()) as T;
    materials.set(key, value);
    return value;
  };
  const mesh = (data: Triangles, shape: Shape) => {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.BufferAttribute(data.positions, 3));
    geometry.setIndex(new THREE.BufferAttribute(data.triangles, 1));
    const style = shape.style;
    // Only the lit material reads normals.
    if (style.lit !== false) geometry.computeVertexNormals();
    const passes = style.depth === 'model' ? depthPasses(style.opacity ?? 1) : [null];
    passes.forEach((pass, i) => {
      const surface = material(`mesh:${JSON.stringify([style, i])}`, () => {
        const options = {
          color: style.color,
          side: THREE.DoubleSide,
          transparent: style.depth === 'front' || (style.opacity ?? 1) < 1,
          opacity: style.opacity ?? 1,
          depthTest: style.depth !== 'front',
          depthWrite: style.depth !== 'front' && (style.opacity ?? 1) >= 1,
          polygonOffset: style.depth === 'offset',
          polygonOffsetFactor: -1,
          polygonOffsetUnits: -1,
          ...pass,
        };
        return style.lit === false
          ? new THREE.MeshBasicMaterial(options)
          : new THREE.MeshStandardMaterial({ ...options, roughness: 0.5 });
      });
      const object = new THREE.Mesh(geometry, surface);
      if (style.depth === 'front' || style.depth === 'model')
        object.renderOrder = FRONT_OVERLAY_ORDER + (pass && i === 0 ? 0.01 : 0);
      group.add(object);
    });
  };
  const line = (points: Point3[], shape: Shape) => {
    const s = shape.style;
    const draw = (color: string, width: number, dashed: boolean) => {
      const geometry = new LineGeometry();
      geometry.setPositions(points.flat());
      const passes = s.depth === 'model' ? depthPasses(s.opacity ?? 1) : [null];
      passes.forEach((pass, i) => {
        const stroke = material(`line:${JSON.stringify([s, color, width, dashed, i])}`, () => {
          const made = new LineMaterial({
            color,
            linewidth: width,
            opacity: s.opacity ?? 1,
            transparent: s.depth === 'front' || s.onTop || (s.opacity ?? 1) < 1,
            depthTest: s.depth !== 'front',
            depthWrite: false,
            dashed,
            dashSize: s.dash?.[0] ?? 1,
            gapSize: s.dash?.[1] ?? 1,
            ...pass,
          });
          return pass ? biasDepth(made) : made;
        });
        const object = new Line2(geometry, stroke);
        if (s.depth === 'front' || s.depth === 'model')
          object.renderOrder =
            FRONT_OVERLAY_ORDER + (s.onTop ? 0.1 : 0) + (pass && i === 0 ? 0.01 : 0);
        else if (s.onTop) object.renderOrder = 1;
        if (dashed) object.computeLineDistances();
        if (i === 0 && shape.type === 'line' && shape.arrows && points.length > 1)
          stopAtHeads(object, points, shape.arrows);
        group.add(object);
      });
    };
    if (s.halo) draw(s.halo.color, (s.width ?? 1) + 2 * s.halo.width, false);
    draw(s.color, s.width ?? 1, !!s.dash);
    if (shape.type === 'line' && shape.arrows) {
      for (const end of ['start', 'end'] as const) {
        if (shape.arrows !== end && shape.arrows !== 'both') continue;
        const tip = end === 'start' ? points[0] : points[points.length - 1];
        const neighbor = end === 'start' ? points[1] : points[points.length - 2];
        if (!tip || !neighbor) continue;
        const direction = new THREE.Vector3(...tip).sub(new THREE.Vector3(...neighbor)).normalize();
        // A unit cone with its tip at the origin, pointing along +y, scaled by `fitToPixels`.
        const geometry = new THREE.ConeGeometry(ARROW_WIDTH / 2 / ARROW_LENGTH, 1, 12);
        geometry.translate(0, -0.5, 0);
        const passes = s.depth === 'model' ? depthPasses(s.opacity ?? 1) : [null];
        passes.forEach((pass, i) => {
          const cone = new THREE.Mesh(
            geometry,
            material(`arrow:${JSON.stringify([s.color, s.depth, s.opacity, i])}`, () => {
              const made = new THREE.MeshBasicMaterial({
                color: s.color,
                depthTest: s.depth !== 'front',
                depthWrite: s.depth !== 'front',
                transparent: s.depth === 'front',
                ...pass,
              });
              return pass ? biasDepth(made) : made;
            }),
          );
          cone.position.set(...tip);
          cone.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), direction);
          cone.renderOrder =
            s.depth === 'front' || s.depth === 'model'
              ? FRONT_OVERLAY_ORDER + 0.1 + (pass && i === 0 ? 0.01 : 0)
              : 1;
          const fit: Fit = (viewport, camera, state) => {
            const at = new THREE.Vector3().setFromMatrixPosition(cone.matrixWorld);
            cone.scale.setScalar(ARROW_LENGTH * pixelSize(viewport, camera, state, at));
            cone.updateMatrixWorld();
          };
          cone.userData.fit = fit;
          group.add(cone);
        });
      }
    }
  };
  // Polygons with the same style share one mesh, so a face highlighted triangle by triangle is one
  // draw call, not one for each triangle.
  // The mesh goes where the first of them is, keeping the shapes' order.
  const polygons = new Map<string, { positions: number[]; triangles: number[] }>();
  // A face highlighted triangle by triangle gives each triangle a style of its own, with the same
  // values: the key of the one before is used again without writing it out.
  let lastStyle: Shape['style'] | undefined;
  let lastKey = '';
  const styleKey = (style: Shape['style']) => {
    if (
      !lastStyle ||
      Object.keys(style).length !== Object.keys(lastStyle).length ||
      Object.entries(style).some(([k, v]) => lastStyle?.[k as keyof Shape['style']] !== v)
    )
      lastKey = JSON.stringify(style);
    lastStyle = style;
    return lastKey;
  };
  const polygonKeys = new Map<Shape, string>();
  for (const shape of shapes) {
    if (shape.type !== 'polygon') continue;
    const key = styleKey(shape.style);
    polygonKeys.set(shape, key);
    let joined = polygons.get(key);
    if (!joined) {
      joined = { positions: [], triangles: [] };
      polygons.set(key, joined);
    }
    // Added to the shared lists directly, with no arrays of its own for each triangle.
    const base = joined.positions.length / 3;
    const points = shape.points;
    if (points.length === 3) {
      for (const p of points) joined.positions.push(p[0], p[1], p[2]);
      if (!inLine(points[0], points[1], points[2])) joined.triangles.push(base, base + 1, base + 2);
      continue;
    }
    const piece = polygonTriangles(points);
    for (const v of piece.positions) joined.positions.push(v);
    for (const t of piece.triangles) joined.triangles.push(t + base);
  }
  for (const shape of shapes) {
    switch (shape.type) {
      case 'box':
        mesh(boxTriangles(shape.min, shape.max), shape);
        break;
      case 'tube':
        mesh(tubeTriangles(shape.points, shape.radius), shape);
        break;
      case 'polygon': {
        const key = polygonKeys.get(shape) ?? JSON.stringify(shape.style);
        const joined = polygons.get(key);
        if (joined)
          mesh(
            {
              positions: new Float32Array(joined.positions),
              triangles: new Uint32Array(joined.triangles),
            },
            shape,
          );
        polygons.delete(key);
        break;
      }
      case 'line':
        if (shape.points.length > 1) line(shape.points, shape);
        break;
      case 'dimension':
        line([shape.a, shape.b], shape);
        for (const p of [shape.a, shape.b])
          line(
            [
              [p[0] - 6, p[1], p[2]],
              [p[0] + 6, p[1], p[2]],
            ],
            shape,
          );
        break;
      case 'point': {
        const geometry = new THREE.BufferGeometry().setFromPoints([
          new THREE.Vector3(...shape.position),
        ]);
        const style = shape.style;
        const passes = style.depth === 'model' ? depthPasses(style.opacity ?? 1) : [null];
        passes.forEach((pass, i) => {
          const object = new THREE.Points(
            geometry,
            material(`point:${JSON.stringify([style, shape.diameter, i])}`, () => {
              const made = new THREE.PointsMaterial({
                color: style.color,
                size: shape.diameter,
                depthTest: style.depth !== 'front',
                depthWrite: style.depth !== 'front',
                opacity: style.opacity ?? 1,
                transparent: style.depth === 'front' || (style.opacity ?? 1) < 1,
                ...pass,
              });
              return pass ? biasDepth(made) : made;
            }),
          );
          if (style.depth === 'front' || style.depth === 'model')
            object.renderOrder = FRONT_OVERLAY_ORDER + 0.2 + (pass && i === 0 ? 0.01 : 0);
          group.add(object);
        });
        break;
      }
      case 'label':
        break;
    }
  }
  return group;
}
