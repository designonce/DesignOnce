// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `depthMode: 'underlay'` draws a surface and its edges under everything: in the opaque pass before
// the rest, blended by its alpha, writing no depth.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { checkStyle } from '../../src/core/style.ts';
import { StyleTexture } from '../../src/render/style-texture.ts';
import {
  DEFAULT_RENDER,
  renderOrder,
  seeThroughOf,
  setUnderlay,
  surfaceMaterial,
  UNDERLAY_ORDER,
} from '../../src/render/variants.ts';

test('an underlay surface draws first, blended, with no depth', () => {
  const render = { ...DEFAULT_RENDER, depthMode: 'underlay' as const };
  assert.ok(renderOrder(render) < renderOrder(DEFAULT_RENDER));
  assert.equal(renderOrder(render), UNDERLAY_ORDER);
  const styles = new StyleTexture();
  const solid = surfaceMaterial(
    render,
    () => styles,
    () => '#ffffff',
    '#a3b9c8',
  );
  for (const material of [solid, seeThroughOf(solid)]) {
    assert.ok(material);
    assert.equal(material.transparent, false, 'drawn in the opaque pass');
    assert.equal(material.depthWrite, false, 'writes no depth');
    assert.equal(material.blending, THREE.CustomBlending, 'blended by its alpha');
    assert.equal(material.blendSrc, THREE.SrcAlphaFactor);
    assert.equal(material.blendDst, THREE.OneMinusSrcAlphaFactor);
  }
  const normal = surfaceMaterial(
    DEFAULT_RENDER,
    () => styles,
    () => '#ffffff',
    '#a3b9c8',
  );
  assert.equal(normal.blending, THREE.NormalBlending);
  assert.equal(seeThroughOf(normal)?.transparent, true);
});

test('an edge material goes back to normal blending when it is no longer an underlay', () => {
  const material = new THREE.MeshBasicMaterial({ transparent: true });
  setUnderlay(material, true);
  assert.equal(material.transparent, false);
  assert.equal(material.blending, THREE.CustomBlending);
  setUnderlay(material, false);
  assert.equal(material.blending, THREE.NormalBlending);
});

test('underlay is a depth mode a style takes', () => {
  assert.doesNotThrow(() => checkStyle({ depthMode: 'underlay' }, 'style'));
});
