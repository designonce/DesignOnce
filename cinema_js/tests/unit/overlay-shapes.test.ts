// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import type { CameraState } from '../../src/core/camera.ts';
import { project } from '../../src/core/projection.ts';
import { COVERED_OPACITY } from '../../src/render/depth-rings.ts';
import {
  drawShapes,
  FRONT_OVERLAY_ORDER,
  fitToPixels,
  MODEL_DEPTH_BIAS,
} from '../../src/render/overlay-shapes.ts';
import { placeCamera } from '../../src/render/scene.ts';
import { DEFAULT_RENDER, DEPTH_CLEAR_ORDER, renderOrder } from '../../src/render/variants.ts';

/** The meshes drawShapes makes, with one material each. */
type ShapeMesh = THREE.Mesh<THREE.BufferGeometry, THREE.Material>;

const ortho = (group: THREE.Group, half: number) =>
  fitToPixels(
    group,
    { width: 500, height: 500 },
    new THREE.OrthographicCamera(-half, half, half, -half),
    { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: half * 2 },
  );

const arrow = (arrows: 'end' | 'both') =>
  drawShapes([
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [20, 0, 0],
      ],
      arrows,
      style: { color: '#ff0000' },
    },
  ]);
const isCone = (c: THREE.Object3D): c is THREE.Mesh =>
  c instanceof THREE.Mesh && c.geometry instanceof THREE.ConeGeometry;

test('polygons with one style draw as one mesh holding all their triangles', () => {
  const triangle = (x: number, color: string) => ({
    type: 'polygon' as const,
    points: [
      [x, 0, 0],
      [x + 1, 0, 0],
      [x, 1, 0],
    ] as [number, number, number][],
    style: { color, opacity: 0.5, depth: 'front' as const },
  });
  const group = drawShapes([
    triangle(0, '#ff0000'),
    triangle(2, '#00ff00'),
    triangle(4, '#ff0000'),
  ]);
  const meshes = group.children.filter((c): c is THREE.Mesh => c instanceof THREE.Mesh);
  assert.equal(meshes.length, 2);
  const red = meshes.find(
    (m) => (m.material as THREE.MeshBasicMaterial).color.getHexString() === 'ff0000',
  );
  assert.ok(red, 'the red triangles are drawn');
  assert.deepEqual(Array.from(red.geometry.getIndex()?.array ?? []), [0, 1, 2, 3, 4, 5]);
  assert.deepEqual(
    Array.from(red.geometry.getAttribute('position').array),
    [0, 0, 0, 1, 0, 0, 0, 1, 0, 4, 0, 0, 5, 0, 0, 4, 1, 0],
  );
});

test('front overlay lines draw after x-ray edges and above their translucent fill', () => {
  const group = drawShapes([
    {
      type: 'polygon',
      points: [
        [0, 0, 0],
        [1, 0, 0],
        [0, 1, 0],
      ],
      style: { color: '#ff0000', opacity: 0.5, depth: 'front' },
    },
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [1, 0, 0],
      ],
      style: { color: '#ff0000', depth: 'front', onTop: true },
    },
  ]);
  const [fill, line] = group.children as ShapeMesh[];
  assert.ok(FRONT_OVERLAY_ORDER > DEPTH_CLEAR_ORDER);
  assert.ok(FRONT_OVERLAY_ORDER > renderOrder({ ...DEFAULT_RENDER, depthMode: 'xray' }) + 0.3);
  assert.equal(fill.renderOrder, FRONT_OVERLAY_ORDER);
  assert.ok(line.renderOrder > fill.renderOrder);
  assert.equal(line.material.transparent, true);
  assert.equal(line.material.depthTest, false);
});

test('reference plane fill and outline draw against model depth without writing it', () => {
  const group = drawShapes([
    {
      type: 'polygon',
      points: [
        [0, 0, 0],
        [2, 0, 0],
        [0, 2, 0],
      ],
      style: { color: '#ff8800', opacity: 0.3, depth: 'model', lit: false },
    },
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [2, 0, 0],
        [0, 2, 0],
        [0, 0, 0],
      ],
      style: { color: '#ff8800', opacity: 0.6, depth: 'model', width: 2, onTop: true },
    },
  ]);
  const [fillFront, fillCovered, lineFront, lineCovered] = group.children as ShapeMesh[];
  for (const [front, covered, opacity] of [
    [fillFront, fillCovered, 0.3],
    [lineFront, lineCovered, 0.6],
  ] as const) {
    assert.equal(front.material.depthFunc, THREE.LessEqualDepth);
    assert.equal(covered.material.depthFunc, THREE.GreaterDepth);
    assert.equal(front.material.opacity, opacity);
    assert.equal(covered.material.opacity, opacity * COVERED_OPACITY);
    assert.equal(front.material.depthWrite, false);
    assert.equal(covered.material.depthWrite, false);
    assert.equal(front.geometry, covered.geometry);
    assert.ok(front.renderOrder > covered.renderOrder);
  }
  assert.ok(lineCovered.renderOrder > fillFront.renderOrder);
  assert.ok(fillCovered.renderOrder > DEPTH_CLEAR_ORDER);
});

test('moving overlay lines retain their materials while colour changes replace them', () => {
  const shapes = (end: number, color: string): Parameters<typeof drawShapes>[0] => [
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [end, 0, 0],
      ],
      style: { color, width: 2 },
    },
  ];
  const first = drawShapes(shapes(10, '#ff0000'));
  const moved = drawShapes(shapes(20, '#ff0000'), first);
  const recoloured = drawShapes(shapes(20, '#0000ff'), moved);
  const a = first.children[0] as THREE.Mesh;
  const b = moved.children[0] as THREE.Mesh;
  const c = recoloured.children[0] as THREE.Mesh;
  assert.equal(b.material, a.material);
  assert.notEqual(b.geometry, a.geometry);
  assert.equal(b.geometry.getAttribute('instanceEnd').getX(0), 20);
  assert.notEqual(c.material, b.material);
});

test('arrowed model lines update one shared position buffer per fit', () => {
  const group = drawShapes([
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [20, 0, 0],
      ],
      arrows: 'end',
      style: { color: '#ff0000', depth: 'model' },
    },
  ]);
  const [front, covered] = group.children as ShapeMesh[];
  assert.equal(front.geometry, covered.geometry);
  const start = front.geometry.getAttribute('instanceStart') as THREE.InterleavedBufferAttribute;
  const end = front.geometry.getAttribute('instanceEnd') as THREE.InterleavedBufferAttribute;
  const buffer = start.data;
  const version = buffer.version;
  ortho(group, 50);
  assert.equal(buffer.version, version + 1, 'both depth passes fit their shared geometry once');
  const firstEnd = end.getX(0);
  ortho(group, 100);
  assert.equal(front.geometry.getAttribute('instanceStart'), start);
  assert.equal(front.geometry.getAttribute('instanceEnd'), end);
  assert.equal(start.data, buffer);
  assert.equal(end.data, buffer);
  assert.equal(buffer.version, version + 2);
  assert.ok(end.getX(0) < firstEnd, 'the line is trimmed farther when zoomed out');
});

test('an arrowhead is 22 pixels long however far the camera is', () => {
  const group = arrow('end');
  const cone = group.children.find(isCone);
  assert.ok(cone, 'the arrow has a cone');
  for (const [half, scale] of [
    [50, 4.4],
    [500, 44],
  ]) {
    // An orthographic view `2 * half` millimetres tall on 500 pixels.
    ortho(group, half);
    assert.ok(Math.abs(cone.scale.x - scale) < 1e-9, `${cone.scale.x} for a view ${2 * half} tall`);
  }
});

test('perspective arrowheads and shortened lines stay 22 pixels at two depths in a cropped capture', () => {
  const viewport = { width: 400, height: 250 };
  const distance = 100;
  const state: CameraState = {
    projection: 'perspective',
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    distance,
    fov: 50,
    height: 2 * distance * Math.tan((50 * Math.PI) / 360),
    filmGauge: 35,
    filmOffset: 4,
    viewOffset: { fullWidth: 800, fullHeight: 500, x: 170, y: 100, width: 400, height: 250 },
  };
  const camera = new THREE.PerspectiveCamera();
  placeCamera(camera, state, viewport.width / viewport.height);
  for (const z of [0, 45]) {
    const group = arrow('end');
    group.position.z = z;
    fitToPixels(group, viewport, camera, state);
    const cone = group.children.find(isCone);
    const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
    assert.ok(cone && line);
    const tip = project(state, viewport, [20, 0, z]);
    const base = project(state, viewport, [20 - cone.scale.y, 0, z]);
    const trimmed = line.geometry.getAttribute('instanceEnd').getX(0);
    assert.ok(Math.abs(tip.x - base.x - 22) < 1e-5, `${z}: cone ${tip.x - base.x}`);
    assert.ok(Math.abs(trimmed - (20 - cone.scale.y)) < 1e-5, `${z}: line ${trimmed}`);
  }
});

test('an arrowed line ends at the base of each head, so its end never shows past a tip', () => {
  const group = arrow('both');
  const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
  assert.ok(line, 'the arrow has a line');
  // 0.2 mm a pixel: each head is 4.4 mm long.
  ortho(group, 50);
  const start = line.geometry.getAttribute('instanceStart');
  const end = line.geometry.getAttribute('instanceEnd');
  assert.ok(
    Math.abs(start.getX(0) - 4.4) < 1e-6 && Math.abs(end.getX(0) - 15.6) < 1e-6,
    `${start.getX(0)} to ${end.getX(0)}`,
  );
});

test('a line shorter than its two heads ends at its middle from both ends', () => {
  const group = drawShapes([
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [2, 0, 0],
      ],
      arrows: 'both',
      style: { color: '#ff0000' },
    },
  ]);
  const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
  assert.ok(line, 'the arrow has a line');
  // 0.2 mm a pixel: each head is 4.4 mm long, longer than half the line.
  ortho(group, 50);
  const start = line.geometry.getAttribute('instanceStart');
  const end = line.geometry.getAttribute('instanceEnd');
  assert.ok(
    Math.abs(start.getX(0) - 1) < 1e-6 && Math.abs(end.getX(0) - 1) < 1e-6,
    `${start.getX(0)} to ${end.getX(0)}`,
  );
});

test('reference points, lines and arrowheads draw against model depth, moved towards the camera', () => {
  const group = drawShapes([
    {
      type: 'point',
      position: [0, 0, 0],
      diameter: 8,
      style: { color: '#ff8800', depth: 'model' },
    },
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [2, 0, 0],
      ],
      arrows: 'end',
      style: { color: '#ff8800', depth: 'model', width: 2 },
    },
  ]);
  const objects = group.children as ShapeMesh[];
  assert.equal(objects.length, 6, 'two passes each of the point, the line and the arrowhead');
  for (let i = 0; i < objects.length; i += 2) {
    const [front, covered] = [objects[i], objects[i + 1]];
    assert.equal(front.material.depthFunc, THREE.LessEqualDepth);
    assert.equal(covered.material.depthFunc, THREE.GreaterDepth);
    assert.equal(covered.material.opacity, COVERED_OPACITY);
    assert.equal(front.material.depthWrite, false);
    assert.ok(front.renderOrder > covered.renderOrder);
    for (const pass of [front, covered]) {
      const shader = {
        vertexShader: 'main(){\n#include <logdepthbuf_vertex>\n}',
      } as unknown as THREE.WebGLProgramParametersWithUniforms;
      pass.material.onBeforeCompile(shader, {} as THREE.WebGLRenderer);
      assert.ok(shader.vertexShader.includes(`float shift = ${MODEL_DEPTH_BIAS.toFixed(4)}`));
    }
  }
});
