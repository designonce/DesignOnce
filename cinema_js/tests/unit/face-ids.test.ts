// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  BufferGeometry,
  Color,
  InstancedMesh,
  Matrix4,
  OrthographicCamera,
  type WebGLRenderer,
} from 'three';
import { FaceIdPass, type IdDraw } from '../../src/render/face-ids.ts';

test('the ID pass disposes temporary meshes without disposing body geometry', () => {
  const geometry = new BufferGeometry();
  let geometryDisposals = 0;
  geometry.addEventListener('dispose', () => geometryDisposals++);
  let disposed = 0;
  const original = InstancedMesh.prototype.dispose;
  InstancedMesh.prototype.dispose = function () {
    disposed++;
    original.call(this);
  };
  const renderer = {
    getRenderTarget: () => null,
    getClearColor: () => new Color(),
    getClearAlpha: () => 1,
    setRenderTarget: () => {},
    setClearColor: () => {},
    clear: () => {},
    render: () => {},
    readRenderTargetPixels: () => {},
  } as unknown as WebGLRenderer;
  const pass = new FaceIdPass(renderer);
  const draw = {
    geometry,
    matrices: [new Matrix4()],
    styles: { texture: null },
    planes: [],
    clipIntersection: false,
    faceCount: 1,
    base: 0,
    model: 'box',
    body: 'box',
    faceIds: ['face'],
  } as unknown as IdDraw;
  try {
    pass.read(
      [draw],
      new OrthographicCamera(-1, 1, 1, -1),
      { left: 0, top: 0, right: 4, bottom: 4 },
      { left: 0, top: 0, width: 4, height: 4 },
      1,
    );
    assert.equal(disposed, 1);
    assert.equal(geometryDisposals, 0);
  } finally {
    InstancedMesh.prototype.dispose = original;
    pass.dispose();
    geometry.dispose();
  }
});
