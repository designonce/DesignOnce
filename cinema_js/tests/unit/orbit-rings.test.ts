// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The orbit rings grow when an orbit starts and shrink when it ends, asking for frames meanwhile.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  GreaterDepth,
  LessEqualDepth,
  OrthographicCamera,
  type Scene,
  type WebGLRenderer,
} from 'three';
import { COVERED_OPACITY, depthRings } from '../../src/render/depth-rings.ts';
import { OrbitRings } from '../../src/render/orbit-rings.ts';

test('full rings share depth-tested solid and faint passes', () => {
  const { rings, geometry, materials } = depthRings([0xff0000, 0x00ff00, 0x0000ff], 0.05);
  assert.equal(rings.length, 6);
  for (let i = 0; i < 6; i += 2) {
    assert.equal(rings[i].geometry, geometry);
    assert.equal(rings[i + 1].geometry, geometry);
    assert.equal(rings[i].userData.axis, ['X', 'Y', 'Z'][i / 2]);
    assert.equal(materials[i].depthFunc, LessEqualDepth);
    assert.equal(materials[i + 1].depthFunc, GreaterDepth);
    assert.equal(materials[i + 1].opacity, COVERED_OPACITY);
    assert.equal(materials[i].depthWrite, false);
    assert.equal(materials[i + 1].depthWrite, false);
  }
  geometry.dispose();
  for (const material of materials) material.dispose();
});

test('the rings grow over 150 ms, then shrink about the last pivot', (t) => {
  let clock = 1000;
  t.mock.method(performance, 'now', () => clock);
  let frames = 0;
  const rings = new OrbitRings(() => {
    frames += 1;
  });
  // A 100 mm high view on a 100 px canvas: the full rings are 24 mm in radius.
  const camera = new OrthographicCamera(-50, 50, 50, -50);
  const drawn: number[] = [];
  const renderer = {
    autoClear: true,
    render: (scene: Scene) => drawn.push(scene.scale.x),
  } as unknown as WebGLRenderer;
  const draw = () => {
    drawn.length = 0;
    rings.draw(renderer, camera, 100);
    return drawn[0];
  };

  rings.set([1, 2, 3], clock);
  assert.equal(draw(), undefined, 'nothing at the start');
  clock += 75;
  const half = draw();
  assert.ok(half > 0 && half < 24, `growing: ${half}`);
  clock += 75;
  frames = 0;
  assert.equal(draw(), 24);
  assert.equal(frames, 0, 'no more frames once grown');

  rings.set(null, clock);
  clock += 75;
  const shrinking = draw();
  assert.ok(shrinking > 0 && shrinking < 24, `shrinking: ${shrinking}`);
  assert.ok(frames > 0, 'frames while shrinking');
  clock += 75;
  assert.equal(draw(), undefined, 'gone once shrunk');
});
