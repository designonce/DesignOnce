// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  Box3,
  BoxGeometry,
  CustomBlending,
  DoubleSide,
  InstancedMesh,
  LinearFilter,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  Plane,
  Scene,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { meshOpenings } from '../../src/kernel/openings.ts';
import { copySectionClip, sectionClip } from '../../src/render/section-clip.ts';
import type { SectionHandles } from '../../src/render/section-handles.ts';
import {
  canCap,
  type SectionBody,
  type SectionDraw,
  Sections,
  sectionPlaneMaterial,
} from '../../src/render/sections.ts';
import { StyleTexture, useStyleTexture } from '../../src/render/style-texture.ts';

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

test('sections draw both sides without changing authored sides or stencil counting', () => {
  const styles = new StyleTexture();
  styles.setInstance(0, 0, { side: 'back' });
  assert.equal(styles.sides, 'back');
  styles.sectioned = true;
  assert.equal(styles.sides, 'double');
  const surface = new MeshStandardMaterial();
  useStyleTexture(
    surface,
    () => styles,
    () => '#ffffff',
    'solid',
  );
  const shader = {
    vertexShader: '#include <common>\n#include <begin_vertex>',
    fragmentShader:
      '#include <common>\n#include <color_fragment>\n#include <opaque_fragment>\n#include <normal_fragment_maps>\n#include <colorspace_fragment>',
    uniforms: {} as Record<string, { value: unknown }>,
  };
  surface.onBeforeCompile(shader as never, {} as WebGLRenderer);
  assert.match(shader.fragmentShader, /!sectionInterior && vSide < 0.5/);
  assert.match(shader.fragmentShader, /!gl_FrontFacing\) diffuseColor.rgb \*= 0.65/);
  surface.onBeforeRender(
    {} as never,
    {} as never,
    {} as never,
    {} as never,
    {} as never,
    {} as never,
  );
  assert.equal(shader.uniforms.sectionInterior.value, true);
  const stencil = new MeshStandardMaterial();
  useStyleTexture(
    stencil,
    () => styles,
    () => '#ffffff',
    'cap',
  );
  const capShader = { ...shader, uniforms: {} as Record<string, { value: unknown }> };
  stencil.onBeforeCompile(capShader as never, {} as WebGLRenderer);
  assert.match(capShader.fragmentShader, /STYLE_PASS == 1 \|\| STYLE_PASS == 2/);
  styles.sectioned = false;
  assert.equal(styles.sides, 'back');
  styles.dispose();
  surface.dispose();
  stencil.dispose();
});

test('drawn section plane fades by its local distance texture on both sides', () => {
  const material = sectionPlaneMaterial();
  assert.ok(material instanceof MeshBasicMaterial);
  assert.equal(material.depthTest, true);
  assert.equal(material.depthWrite, false);
  assert.equal(material.transparent, false, 'the plane blends before opaque caps');
  assert.equal(material.blending, CustomBlending);
  const shader = {
    vertexShader: '#include <common>\n#include <begin_vertex>',
    fragmentShader: '#include <common>\n#include <color_fragment>',
    uniforms: {},
  };
  material.onBeforeCompile(shader as never, {} as WebGLRenderer);
  assert.equal(material.side, DoubleSide);
  assert.equal(material.field.sectionDistance.value.minFilter, LinearFilter);
  assert.match(shader.vertexShader, /vSectionUv = uv/);
  assert.match(shader.fragmentShader, /texture2D\(sectionDistance, vSectionUv\)/);
  assert.match(shader.fragmentShader, /smoothstep\(0\.0, 1\.0, distanceToCut\)/);
  assert.deepEqual(shader.uniforms, material.field);
  let disposed = false;
  material.field.sectionDistance.value.addEventListener('dispose', () => {
    disposed = true;
  });
  material.dispose();
  assert.ok(disposed, 'disposing the plane frees its field');
});

test('section outlines include visible wireframe faces but not hidden faces', () => {
  const styles = new StyleTexture();
  styles.setInstance(0, 0, { surface: 'wireframe' });
  assert.equal(styles.drawn(0, 0), false);
  assert.equal(styles.sectionOutlineShown(0, 0), true);
  styles.setInstance(0, 0, { visible: false });
  assert.equal(styles.sectionOutlineShown(0, 0), false);
  styles.dispose();
});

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

test('part-coloured cap highlights find bodies across fresh draw wrappers', () => {
  const three = new Scene();
  const sections = new Sections(three, {} as WebGLRenderer, () => '#ffffff');
  const geometry = new BoxGeometry();
  const surface = new MeshStandardMaterial({ color: '#808080' });
  const object = new Mesh(geometry, surface);
  const styles = new StyleTexture();
  three.add(object);
  const body = (): SectionBody => ({
    model: 'model',
    object,
    geometry,
    surface,
    closed: true,
    styles: () => styles,
    looks: () => [{ color: '', shown: true }],
    capVisible: () => [true],
    bounds: () => new Box3(new Vector3(-1, -1, -1), new Vector3(1, 1, 1)),
    materials: () => [surface],
    edgeMaterials: () => [],
    placements: () => [new Matrix4()],
    edgeMeshes: () => [],
  });
  sections.set([{ ...draw([0, 0, 1, 0]), cap: 'part', show: true }]);
  sections.prepare(() => [body()]);
  const plane = three.getObjectByName('section plane') as Mesh;
  assert.ok(plane);
  assert.ok(plane.visible);
  assert.ok(plane.renderOrder > object.renderOrder);
  const cap = three.getObjectByName('section cap');
  assert.ok(cap && plane.renderOrder < cap.renderOrder, 'the opaque cap covers the plane');
  const texture = (plane.material as ReturnType<typeof sectionPlaneMaterial>).field.sectionDistance
    .value;
  assert.equal(texture.image.width, 192);
  assert.equal(texture.image.data[96 * 192 + 96], 0, 'filled even without an outline');
  const version = texture.version;
  sections.prepare(() => [body()]);
  assert.equal(texture.version, version, 'unchanged draws do not recompute the field');
  sections.set([{ ...draw([0, 0, 1, 3]), cap: 'part', show: true }]);
  sections.prepare(() => [body()]);
  assert.equal(plane.visible, false, 'no glow when the plane misses the model');
  sections.set([{ ...draw([0, 0, 1, 0]), cap: 'part', show: true }]);
  sections.prepare(() => [body()]);
  assert.equal(plane.visible, true);
  assert.ok(texture.version > version, 'moving the plane refreshes the field');
  object.visible = false;
  sections.moved();
  sections.prepare(() => [body()]);
  assert.equal(plane.visible, false, 'hiding bodies removes their glow');
  object.visible = true;
  sections.moved();
  sections.prepare(() => [body()]);
  assert.equal(plane.visible, true);
  sections.setWireframe('#808080');
  sections.prepare(() => [body()]);
  assert.ok(three.getObjectByName('section plane'), 'wireframe still draws the faded plane');
  sections.setWireframe(null);
  sections.prepare(() => [body()]);
  sections.setHighlights('hover', [{ object, instance: 0, section: 0, color: '#ff8000' }], []);
  sections.prepare(() => [body()]);
  assert.ok(three.getObjectByName('section highlight cap'));
  sections.setHighlights('hover', [], []);
  sections.prepare(() => [body()]);
  assert.equal(three.getObjectByName('section highlight cap'), undefined);
  sections.set([]);
  sections.prepare(() => [body()]);
  assert.equal(three.getObjectByName('section plane'), undefined);
  sections.dispose();
  styles.dispose();
  geometry.dispose();
  surface.dispose();
});

test('caps exclude kept mesh openings per instance and update without rebuilding stencils', () => {
  const three = new Scene();
  const sections = new Sections(three, {} as WebGLRenderer, () => '#fff');
  const geometry = new BoxGeometry(2, 2, 2);
  // BoxGeometry's last two triangles are the -Z face.
  const index = geometry.getIndex();
  assert.ok(index);
  const triangles = Uint32Array.from(Array.from(index.array).slice(0, -6));
  geometry.setIndex(Array.from(triangles));
  const openings = meshOpenings([
    {
      positions: geometry.getAttribute('position').array as Float32Array,
      triangles,
    },
  ]);
  assert.equal(openings.length, 12);
  assert.ok(openings.every((v, i) => i % 3 !== 2 || v === -1));
  const surface = new MeshStandardMaterial();
  const object = new InstancedMesh(geometry, surface, 3);
  const placements = [
    new Matrix4(),
    new Matrix4().makeRotationY(Math.PI),
    new Matrix4().makeTranslation(4, 0, 2),
  ];
  placements.forEach((m, i) => {
    object.setMatrixAt(i, m);
  });
  const styles = new StyleTexture();
  three.add(object);
  const body: SectionBody = {
    model: 'model',
    object,
    geometry,
    surface,
    closed: true,
    openings,
    styles: () => styles,
    looks: () => placements.map(() => ({ color: '', shown: true })),
    capVisible: () => [true, true, true],
    bounds: () => new Box3(new Vector3(-1, -1, -1), new Vector3(5, 1, 3)),
    materials: () => [surface],
    edgeMaterials: () => [],
    edgeMeshes: () => [],
    placements: () => placements,
  };
  const plane = [0, 0, 1, 0];
  assert.deepEqual(
    placements.map((m) => canCap(body, m, plane)),
    [true, false, false],
  );
  assert.equal(canCap({ ...body, closed: false }, placements[0], plane), false);
  assert.equal(canCap(body, placements[0], [0, 0, 1, -1]), false, 'a touching hole is kept');
  sections.set([{ ...draw(plane), cap: '#808080' }]);
  sections.prepare(() => [body]);
  const stencils = object.children.filter((m) => m.name === 'section stencil') as InstancedMesh[];
  assert.equal(stencils.length, 2);
  const active = (mesh: InstancedMesh) =>
    placements.map((_, i) => {
      const m = new Matrix4();
      mesh.getMatrixAt(i, m);
      return m.determinant() !== 0;
    });
  for (const stencil of stencils) assert.deepEqual(active(stencil), [true, false, false]);
  sections.set([{ ...draw([0, 0, -1, 0]), cap: '#808080' }]);
  sections.prepare(() => [body]);
  assert.deepEqual(
    object.children.filter((m) => m.name === 'section stencil'),
    stencils,
  );
  for (const stencil of stencils) assert.deepEqual(active(stencil), [false, true, true]);
  placements[0].makeTranslation(0, 0, 3);
  object.setMatrixAt(0, placements[0]);
  sections.moved();
  sections.prepare(() => [body]);
  for (const stencil of stencils) assert.deepEqual(active(stencil), [true, true, true]);
  sections.set([]);
  sections.prepare(() => [body]);
  assert.equal(object.children.filter((m) => m.name === 'section stencil').length, 0);
  sections.dispose();
  geometry.dispose();
  surface.dispose();
  styles.dispose();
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
  const a = { ...draw([0, 0, 1, 0]), handle: true as const };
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
  sections.set([draw([0, 0, 1, -9]), { ...a, handle: true, plane: [0, 1, 0, 6] }], {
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
