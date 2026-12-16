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
  Texture,
  Vector3,
  type WebGLRenderer,
  WebGLRenderTarget,
} from 'three';
import { FaceIdPass, type IdDraw } from '../../src/render/face-ids.ts';
import type { GpuLimits } from '../../src/render/gpu-context.ts';

test('growing boxes read only their pixels from one full-view face ID render', () => {
  const geometry = new BufferGeometry();
  let renders = 0;
  let pixelsRead = 0;
  const scissors: number[][] = [];
  const scissorTests: boolean[] = [];
  const reads: number[][] = [];
  let disposedTargets = 0;
  const originalDispose = WebGLRenderTarget.prototype.dispose;
  WebGLRenderTarget.prototype.dispose = function () {
    disposedTargets++;
    originalDispose.call(this);
  };
  let checks = 0;
  const renderer = {
    getContext: () => ({
      FRAMEBUFFER: 0x8d40,
      isContextLost: () => false,
      FRAMEBUFFER_COMPLETE: 0x8cd5,
      checkFramebufferStatus: () => {
        checks++;
        return 0x8cd5;
      },
    }),
    getRenderTarget: () => null,
    getClearColor: () => new Color(),
    getClearAlpha: () => 1,
    getScissor: (out: { set: (...values: number[]) => void }) => out,
    getScissorTest: () => false,
    setScissor: (...values: number[]) => {
      scissors.push(values);
    },
    setScissorTest: (enabled: boolean) => {
      scissorTests.push(enabled);
    },
    setRenderTarget: () => {},
    setClearColor: () => {},
    clear: () => {},
    render: () => {
      renders++;
    },
    readRenderTargetPixels: (
      target: WebGLRenderTarget,
      x: number,
      y: number,
      width: number,
      height: number,
      pixels: Uint8Array,
    ) => {
      assert.deepEqual([target.width, target.height], [10, 10]);
      reads.push([x, y, width, height]);
      pixelsRead += width * height;
      for (let row = 0; row < height; row++) {
        for (let column = 0; column < width; column++) {
          pixels[(row * width + column) * 4] = y + row >= 7 ? 2 : 1;
        }
      }
    },
  } as unknown as WebGLRenderer;
  const pass = new FaceIdPass(renderer, limits(12));
  const texture = new Texture();
  const draw = {
    geometry,
    matrices: [new Matrix4()],
    styles: { texture },
    planes: [],
    clipIntersection: false,
    faceCount: 1,
    base: 0,
    model: 'box',
    body: 'box',
    faceIds: ['face'],
  } as unknown as IdDraw;
  const camera = new OrthographicCamera(-1, 1, 1, -1);
  const large = { left: 1, top: 1, right: 9, bottom: 9 };
  const small = { left: 3, top: 3, right: 7, bottom: 7 };
  const rect = { left: 0, top: 0, width: 10, height: 10 };
  try {
    pass.begin();
    assert.deepEqual([...pass.read([draw], camera, small, rect, 1)], [1]);
    assert.deepEqual([...pass.read([draw], camera, large, rect, 1)], [1, 2]);
    assert.deepEqual([...pass.read([draw], camera, small, rect, 1)], [1]);
    assert.equal(renders, 1);
    assert.equal(pixelsRead, 96);
    assert.deepEqual(reads, [
      [3, 3, 4, 4],
      [1, 1, 8, 8],
      [3, 3, 4, 4],
    ]);
    assert.deepEqual(scissors[0], [0, 0, 10, 10]);
    assert.deepEqual(scissorTests, [true, false]);
    camera.position.x = 1;
    assert.deepEqual([...pass.read([draw], camera, large, rect, 1)], [1, 2]);
    assert.equal(renders, 2);
    // Checking a framebuffer waits for the GPU, so a camera move does not check it again.
    assert.equal(checks, 1);
    pass.invalidate(); // A model change invalidates the cached face IDs.
    assert.deepEqual([...pass.read([draw], camera, large, rect, 1)], [1, 2]);
    assert.equal(renders, 3);
    assert.equal(pixelsRead, 224);
    assert.equal(scissorTests.at(-1), false);
    pass.end();
    assert.equal(disposedTargets, 1);
    pass.begin();
    assert.deepEqual([...pass.read([draw], camera, small, rect, 1)], [1]);
    assert.equal(renders, 4);
    pass.end();
    assert.equal(disposedTargets, 2);
  } finally {
    pass.dispose();
    WebGLRenderTarget.prototype.dispose = originalDispose;
    geometry.dispose();
    texture.dispose();
  }
});

test('an oversized view uses bounded box targets and renders each changed box', () => {
  const targets: number[][] = [];
  let renders = 0;
  let complete = true;
  const renderer = {
    getContext: () => ({
      FRAMEBUFFER: 0x8d40,
      isContextLost: () => false,
      FRAMEBUFFER_COMPLETE: 0x8cd5,
      checkFramebufferStatus: () => (complete ? 0x8cd5 : 0),
    }),
    getRenderTarget: () => null,
    getClearColor: () => new Color(),
    getClearAlpha: () => 1,
    getScissor: (out: object) => out,
    getScissorTest: () => false,
    setScissor: () => {},
    setScissorTest: () => {},
    setRenderTarget: (target: WebGLRenderTarget | null) => {
      if (target) {
        assert.ok(target.width <= 12 && target.height <= 12);
        targets.push([target.width, target.height]);
      }
    },
    setClearColor: () => {},
    clear: () => {},
    render: (_scene: object, renderCamera: OrthographicCamera) => {
      renders++;
      if (renders === 1) {
        const corner = new Vector3(-0.8, 0.8, 0).applyMatrix4(renderCamera.projectionMatrix);
        assert.ok(Math.abs(corner.x + 1) < 1e-8);
        assert.ok(Math.abs(corner.y - 1) < 1e-8);
      }
    },
    readRenderTargetPixels: (
      _target: WebGLRenderTarget,
      _x: number,
      _y: number,
      width: number,
      height: number,
      pixels: Uint8Array,
    ) => {
      assert.equal(pixels.length, width * height * 4);
      for (let i = 0; i < pixels.length; i += 4) pixels[i] = Math.max(1, renders - 4);
    },
  } as unknown as WebGLRenderer;
  const pass = new FaceIdPass(renderer, limits(12));
  const camera = new OrthographicCamera(-1, 1, 1, -1);
  const rect = { left: 0, top: 0, width: 10, height: 10 };
  const box = (right: number, bottom: number) => ({ left: 1, top: 1, right, bottom });
  try {
    assert.deepEqual([...pass.read([], camera, box(3, 3), rect, 2)], [1]);
    assert.deepEqual([...pass.read([], camera, box(4, 4), rect, 2)], [1]);
    assert.equal(renders, 2, 'a changing box needs a new cropped render');
    camera.position.x = 1;
    pass.read([], camera, box(4, 4), rect, 2);
    assert.equal(renders, 3);
    pass.invalidate();
    pass.read([], camera, box(4, 4), rect, 2);
    assert.equal(renders, 4);
    assert.deepEqual([...pass.read([], camera, box(9, 9), rect, 2)], [1, 2, 3, 4]);
    assert.equal(renders, 8, 'a box wider and taller than the limit needs four tiles');
    assert.ok(targets.every(([width, height]) => width <= 12 && height <= 12));
    complete = false;
    // A target is checked when it is made or resized; the last tile was 4 by 4, this is 8 by 8.
    assert.throws(() => pass.read([], camera, box(5, 5), rect, 2), /framebuffer/i);
    assert.equal(renders, 8, 'an incomplete target must not be rendered');
  } finally {
    pass.dispose();
  }
});

/** Limits of `size` for both, as a context gives them when it is made. */
function limits(size: number): () => GpuLimits {
  return () => ({ maxTextureSize: size, maxRenderbufferSize: size });
}

/** A renderer that records the scenes it draws, without a drawing context. */
function fakeRenderer(drawn: Object3D[][] = []): WebGLRenderer {
  return {
    getRenderTarget: () => null,
    getClearColor: () => new Color(),
    getClearAlpha: () => 1,
    getContext: () => ({
      FRAMEBUFFER: 0x8d40,
      isContextLost: () => false,
      FRAMEBUFFER_COMPLETE: 0x8cd5,
      checkFramebufferStatus: () => 0x8cd5,
    }),
    getScissor: (out: unknown) => out,
    getScissorTest: () => false,
    setScissor: () => {},
    setScissorTest: () => {},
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
    styles: { texture: new Texture() },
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
    return original.call(this);
  };
  const pass = new FaceIdPass(fakeRenderer(), limits(4096));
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
  const pass = new FaceIdPass(fakeRenderer(drawn), limits(4096));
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

test('contour textures follow the camera without checking the framebuffer each draw', () => {
  const drawn: Object3D[][] = [];
  const renderer = fakeRenderer(drawn);
  const context = renderer.getContext();
  let checks = 0;
  const counted = {
    ...context,
    checkFramebufferStatus: (target: number) => {
      checks++;
      return context.checkFramebufferStatus(target);
    },
  };
  renderer.getContext = () => counted as unknown as WebGL2RenderingContext;
  const pass = new FaceIdPass(renderer, limits(4096), true);
  const geometry = new BufferGeometry();
  const camera = new OrthographicCamera(-1, 1, 1, -1);
  try {
    for (let frame = 0; frame < 5; frame++) {
      camera.position.x = frame;
      pass.contourTextures([draw(geometry)], camera, 8, 8);
    }
    assert.equal(drawn.length, 5, 'each camera move draws the IDs and depth again');
    assert.equal(checks, 1);
    pass.contourTextures([draw(geometry)], camera, 16, 8);
    assert.equal(checks, 2, 'a resized target is checked again');
  } finally {
    pass.dispose();
    geometry.dispose();
  }
});
