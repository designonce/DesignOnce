// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  BufferGeometry,
  Color,
  InstancedMesh,
  Matrix4,
  type Mesh,
  MeshBasicMaterial,
  type Object3D,
  OrthographicCamera,
  type Scene,
  type ShaderMaterial,
  type WebGLRenderer,
} from 'three';
import { FaceIdPass, type IdDraw } from '../../src/render/face-ids.ts';

/** A renderer that records the scenes it draws, without a drawing context. */
function fakeRenderer(drawn: Object3D[][] = []): WebGLRenderer {
  return {
    getRenderTarget: () => null,
    getClearColor: () => new Color(),
    getClearAlpha: () => 1,
    setRenderTarget: () => {},
    setClearColor: () => {},
    clear: () => {},
    render: (scene: Scene) => drawn.push([...scene.children]),
    readRenderTargetPixels: () => {},
  } as unknown as WebGLRenderer;
}

function draw(geometry: BufferGeometry, base = 0, instances = 1): IdDraw {
  return {
    geometry,
    matrices: Array.from({ length: instances }, () => new Matrix4()),
    styles: { texture: null },
    planes: [],
    clipIntersection: false,
    faceCount: 1,
    base,
    model: 'box',
    body: 'box',
    faceIds: ['face'],
  } as unknown as IdDraw;
}

function read(pass: FaceIdPass, draws: IdDraw[], right = 4, occluders: Mesh[] = []): void {
  pass.read(
    draws,
    new OrthographicCamera(-1, 1, 1, -1),
    { left: 0, top: 0, right, bottom: 4 },
    { left: 0, top: 0, width: 8, height: 8 },
    1,
    occluders,
  );
}

test('the ID pass keeps a body mesh between reads and frees it, not the geometry, when the body goes', () => {
  const geometry = new BufferGeometry();
  let geometryDisposals = 0;
  geometry.addEventListener('dispose', () => geometryDisposals++);
  let disposed = 0;
  const original = InstancedMesh.prototype.dispose;
  InstancedMesh.prototype.dispose = function () {
    disposed++;
    original.call(this);
  };
  const pass = new FaceIdPass(fakeRenderer());
  // An occluder's copy shares the source's instance buffers, so the pass never disposes it.
  const occluder = new InstancedMesh(new BufferGeometry(), new MeshBasicMaterial(), 1);
  try {
    read(pass, [draw(geometry)], 4, [occluder]);
    read(pass, [draw(geometry)], 6, [occluder]);
    assert.equal(disposed, 0);
    read(pass, []);
    assert.equal(disposed, 1);
    read(pass, [draw(geometry)]);
    pass.dispose();
    assert.equal(disposed, 2);
    assert.equal(geometryDisposals, 0);
  } finally {
    InstancedMesh.prototype.dispose = original;
    pass.dispose();
    geometry.dispose();
  }
});

test('the ID pass draws every body with one shader and its ids in uniforms, reused between reads', () => {
  const drawn: Object3D[][] = [];
  const pass = new FaceIdPass(fakeRenderer(drawn));
  const a = new BufferGeometry();
  const b = new BufferGeometry();
  try {
    read(pass, [draw(a, 0), draw(b, 1)]);
    const first = drawn[0].map((child) => (child as InstancedMesh).material as ShaderMaterial);
    const firstBases = first.map((material) => material.uniforms.idBase.value);
    // b grows from one instance to two: its mesh is made again, with the same material.
    read(pass, [draw(a, 0), draw(b, 3, 2)], 6);
    const meshes = drawn.map((children) => children as InstancedMesh[]);
    const materials = meshes.map((list) => list.map((mesh) => mesh.material as ShaderMaterial));
    assert.notEqual(first[0], first[1]);
    assert.deepEqual(firstBases, [0, 1]);
    for (const material of first) {
      assert.match(material.vertexShader, /uniform uint idBase;/);
      assert.doesNotMatch(material.vertexShader, /uint\(\d+\)/);
    }
    assert.equal(first[0].vertexShader, first[1].vertexShader);
    assert.deepEqual(materials[1], materials[0]);
    assert.equal(meshes[1][0], meshes[0][0]);
    assert.notEqual(meshes[1][1], meshes[0][1]);
    assert.equal(materials[1][1].uniforms.idBase.value, 3);
    assert.equal(meshes[1][1].count, 2);
  } finally {
    pass.dispose();
    a.dispose();
    b.dispose();
  }
});
