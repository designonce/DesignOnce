// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  Box3,
  BoxGeometry,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Plane,
  Scene,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { copySectionClip, sectionClip } from '../../src/render/section-clip.ts';
import type { SectionHandles } from '../../src/render/section-handles.ts';
import { type SectionBody, type SectionDraw, Sections } from '../../src/render/sections.ts';

const draw = (plane: number[], union = false): SectionDraw => ({
  plane,
  union,
  models: null,
  cap: null,
  outline: null,
  keepEdges: false,
  show: false,
});
const make = () => new Sections(new Scene(), {} as WebGLRenderer, () => '#fff');

test('ordinary sections intersect the union group for CPU picks and edges', () => {
  const sections = make();
  const a = draw([1, 0, 0, 0], true),
    b = draw([0, 1, 0, 0], true),
    user = draw([0, 0, 1, 0]);
  for (const on of [false, true]) {
    sections.set(on ? [user, a, b] : [a, b]);
    for (const x of [-1, 1])
      for (const y of [-1, 1])
        for (const z of [-1, 1]) {
          assert.equal(sections.keeps('model', [x, y, z]), (x > 0 || y > 0) && (!on || z > 0));
        }
    assert.equal(sections.edgeClip('model').ordinary.length, Number(on));
    assert.equal(sections.edgeClip('model').union.length, 2);
  }
  sections.set([user, { ...a, keepEdges: true }, b]);
  assert.equal(sections.edgeClip('model').ordinary.length, 1);
  assert.equal(sections.edgeClip('model').union.length, 0);
  sections.set([{ ...user, models: ['other'] }, a, b]);
  assert.ok(sections.keeps('model', [1, -1, -1]));
});

test('surface, ghost and copied pass shaders combine ordinary and union planes', () => {
  const material = new MeshStandardMaterial();
  const ordinary = [new Plane(new Vector3(0, 0, 1))];
  const union = [new Plane(new Vector3(1, 0, 0)), new Plane(new Vector3(0, 1, 0))];
  const compile = (m: MeshStandardMaterial) => {
    const shader = {
      vertexShader: '',
      fragmentShader: '#include <clipping_planes_fragment>',
      uniforms: {},
    };
    m.onBeforeCompile(shader as never, {} as WebGLRenderer);
    return shader.fragmentShader;
  };
  sectionClip(material, { ordinary, union });
  const source = compile(material);
  assert.match(source, /clippingPlanes\[0\].*\|\|.*clippingPlanes\[1\].*&&.*clippingPlanes\[2\]/);
  const copy = new MeshStandardMaterial();
  copySectionClip(copy, material);
  assert.equal(compile(copy), source);
  sectionClip(material, { ordinary, union, inverse: true });
  assert.match(compile(material), /if \(!/);
  sectionClip(material, { ordinary: [], union: [] });
  assert.equal(compile(material), '#include <clipping_planes_fragment>');
});

test('section pivots survive rotations, index and mode changes, and only recenter for new bounds', () => {
  const positions: number[][] = [];
  let indices: number[] = [];
  const handles = {
    get indices() {
      return indices;
    },
    set(wanted: Array<{ index: number }>) {
      indices = wanted.map((w) => w.index);
    },
    place(_index: number, p: Vector3) {
      positions.push(p.toArray());
    },
    dispose() {},
  } as unknown as SectionHandles;
  const sections = new Sections(new Scene(), {} as WebGLRenderer, () => '#fff', handles);
  const geometry = new BoxGeometry();
  const surface = new MeshStandardMaterial();
  const object = new Mesh(geometry, surface);
  let box = new Box3(new Vector3(-10, -10, -10), new Vector3(10, 10, 10));
  const body = {
    model: 'model',
    object,
    geometry,
    closed: false,
    bounds: () => box,
    materials: () => [surface],
    edgeMaterials: () => [],
    placements: () => [new Matrix4()],
  } as unknown as SectionBody;
  const key = {};
  const a = { ...draw([0, 0, 1, 0]), handle: 'both' as const };
  const place = () => sections.prepare(() => [body]);
  sections.set([a], { keys: [key] });
  place();
  assert.deepEqual(positions.at(-1), [0, 0, 0]);
  sections.set([{ ...a, plane: [1, 0, 0, 3] }], { keys: [key], index: 0, pivot: [3, 4, 5] });
  place();
  assert.deepEqual(positions.at(-1), [3, 4, 5]);
  sections.set([{ ...a, plane: [0, 1, 0, 4] }], { keys: [key] });
  place();
  assert.deepEqual(positions.at(-1), [3, 4, 5]);
  sections.set([draw([0, 0, 1, -9]), { ...a, handle: 'rotate', plane: [0, 1, 0, 6] }], {
    keys: [{}, key],
  });
  place();
  assert.deepEqual(positions.at(-1), [3, 6, 5]);
  box = new Box3(new Vector3(-20, -20, -20), new Vector3(20, 20, 20));
  sections.moved();
  place();
  assert.deepEqual(positions.at(-1), [3, 6, 5]);
  box = new Box3(new Vector3(30, 30, 30), new Vector3(40, 40, 40));
  sections.moved();
  place();
  assert.deepEqual(positions.at(-1), [35, 6, 35]);
  sections.dispose();
  geometry.dispose();
  surface.dispose();
});
