// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Cinema's seven control schemes: which buttons and keys do what, and what the new actions do.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { CameraState } from '../../src/core/camera.ts';
import type { InputEvent } from '../../src/core/controls.ts';
import { Navigation, type NavigationView, schemeAction } from '../../src/core/navigation.ts';
import type { SchemeName } from '../../src/core/options.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
const ctrl = { ...none, ctrlKey: true };
const shift = { ...none, shiftKey: true };
const alt = { ...none, altKey: true };

test("each scheme's buttons and keys are Cinema's table", () => {
  const cases: Array<[SchemeName, number, typeof none, string | null]> = [
    ['default', 1, none, 'orbit'],
    ['default', 2, none, 'pan'],
    ['default', 4, none, 'roll'],
    ['select', 1, none, null],
    ['select', 1, shift, null],
    ['select', 2, none, 'orbit'],
    ['select', 2, shift, 'roll'],
    ['select', 4, none, 'pan'],
    ['catia', 5, none, 'orbit'],
    ['catia', 6, none, 'orbit'],
    ['catia', 4, none, 'pan'],
    ['catia', 1, none, null],
    ['creo', 1, ctrl, 'orbit'],
    ['creo', 4, ctrl, 'pan'],
    ['creo', 1, none, null],
    ['fusion360', 4, shift, 'constrained'],
    ['fusion360', 4, none, 'pan'],
    ['fusion360', 1, none, null],
    ['onshape', 2, ctrl, 'pan'],
    ['onshape', 2, alt, 'constrained'],
    ['onshape', 2, none, 'orbit'],
    ['onshape', 4, none, 'pan'],
    ['siemens-nx', 6, none, 'pan'],
    ['siemens-nx', 4, none, 'orbit'],
    ['solidworks', 4, ctrl, 'pan'],
    ['solidworks', 4, { ...none, metaKey: true }, 'constrained'],
    ['solidworks', 4, shift, 'zoom'],
    ['solidworks', 4, none, 'orbit'],
    ['solidworks', 1, none, null],
  ];
  for (const [scheme, buttons, keys, want] of cases) {
    assert.equal(
      schemeAction(scheme, buttons, keys),
      want,
      `${scheme} ${buttons} ${JSON.stringify(keys)}`,
    );
  }
});

const camera: CameraState = { target: [0, 0, 0], direction: [0, 1, 0], up: [0, 0, 1], height: 100 };
const view = (scheme: SchemeName, at: CameraState = camera): NavigationView => ({
  camera: at,
  width: 400,
  height: 300,
  upAxis: 'z',
  reducedMotion: true,
  bounds: null,
  orbitSensitivity: 1,
  scheme,
  zoomToCursor: false,
  minHeight: 0.01,
  maxHeight: 1e6,
  navigationAnimation: 0,
  pivotHit: [0, 0, 0],
});

/** Drags from (200, 150) by `delta` with `button` and `keys`, and gives the camera after. */
function drag(scheme: SchemeName, button: number, keys: typeof none, delta: [number, number]) {
  const nav = new Navigation();
  let at = camera;
  const send = (event: InputEvent) => {
    const reply = nav.handle(event, view(scheme, at), 0);
    if (reply.camera) at = reply.camera;
  };
  const pointer = { id: 1, device: 'mouse' as const, button, ...keys };
  send({ type: 'pointerdown', x: 200, y: 150, ...pointer });
  send({ type: 'pointermove', x: 200 + delta[0], y: 150 + delta[1], ...pointer });
  send({ type: 'pointerup', x: 200 + delta[0], y: 150 + delta[1], ...pointer });
  return at;
}

test('a SolidWorks Shift-middle drag zooms, down zooming out', () => {
  const out = drag('solidworks', 1, shift, [0, 40]);
  assert.ok(out.height > camera.height, `${out.height}`);
  assert.deepEqual(out.direction, camera.direction);
  const into = drag('solidworks', 1, shift, [0, -40]);
  assert.ok(into.height < camera.height);
});

test('a constrained orbit turns about the world up and keeps the view upright', () => {
  // Fusion 360: Shift and the middle button. A sideways and an upward drag together.
  const turned = drag('fusion360', 1, shift, [60, -30]);
  const [dx, dy, dz] = turned.direction;
  const [ux, uy, uz] = turned.up;
  // Upright: the screen's right stays level, so up lies in the plane of the direction and z.
  const right = [dy * uz - dz * uy, dz * ux - dx * uz, dx * uy - dy * ux];
  assert.ok(Math.abs(right[2]) < 1e-9, `right ${right}`);
  assert.ok(uz > 0);
  assert.notDeepEqual(turned.direction, camera.direction);
});

test('Onshape turns further for a drag, and its wheel zooms twice as far', () => {
  const free = drag('default', 0, none, [50, 0]);
  const onshape = drag('onshape', 2, none, [50, 0]);
  const angle = (c: CameraState) => Math.acos(c.direction[1]);
  assert.ok(Math.abs(angle(onshape) / angle(free) - (2 * Math.PI) / 850 / 0.003) < 1e-6);
  const wheel = (scheme: SchemeName) =>
    new Navigation().handle({ type: 'wheel', x: 200, y: 150, deltaY: 100 }, view(scheme), 0).camera
      ?.height ?? 0;
  assert.ok(Math.abs((wheel('onshape') - 100) / (wheel('default') - 100) - 2) < 1e-9);
});
