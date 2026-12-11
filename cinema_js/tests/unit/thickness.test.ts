// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { MeshStandardMaterial } from 'three';
import { depthShader, useThickness } from '../../src/render/thickness.ts';

test('back depth rejects a different instance and accepts a section exit', () => {
  const shader = () => ({
    uniforms: {} as Record<string, unknown>,
    vertexShader: '#include <common>\n#include <project_vertex>',
    fragmentShader: '#include <common>\n#include <dithering_fragment>',
  });
  const entry = { value: null };
  const surface = shader();
  depthShader(surface, false, entry, 12);
  assert.match(surface.vertexShader, /gl_InstanceID/);
  assert.match(surface.fragmentShader, /first\.g != vLookIdentity \|\| first\.b != vLookInstance/);
  assert.match(surface.fragmentShader, /vLookIdentity/);
  const cap = shader();
  depthShader(cap, true, entry, 0, true);
  assert.doesNotMatch(cap.fragmentShader, /first\.g != vLookIdentity/);
  assert.match(cap.fragmentShader, /first\.gb/);
});

test('thickness keeps explicit colours and ranges, and defaults to a GPU maximum', () => {
  const solid = new MeshStandardMaterial();
  const uniforms = useThickness(solid, ['#ff0000', '#00ff00', '#0000ff']);
  assert.equal(uniforms.thicknessCount.value, 3);
  assert.equal(uniforms.thicknessColors.value[0].getHexString(), 'ff0000');
  assert.equal(uniforms.thicknessColors.value[2].getHexString(), '0000ff');
  uniforms.thicknessRange.value.set(0, 40);
  assert.equal(uniforms.thicknessRange.value.y, 40);
  assert.equal(uniforms.thicknessFront.value, null);
  assert.equal(uniforms.thicknessBack.value, null);
  assert.equal(uniforms.thicknessMaximum.value, null);
  assert.equal(uniforms.thicknessAuto.value, true);
});
