// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The home button: orientation, then position, then zoom, a step a click; a step that changes
// nothing is passed over, and any other change to the view starts again.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { HomeSteps, sameView } from '../../src/core/home.ts';

const box = { min: [-5, -5, -5] as const, max: [5, 5, 5] as const };
const home = {
  direction: [1 / Math.sqrt(3), -1 / Math.sqrt(3), 1 / Math.sqrt(3)] as const,
  up: [0, 0, 1] as const,
};
const iso = home.direction;

const setup = () => {
  const camera = new Camera();
  camera.attach({ bounds: () => box, aspect: () => 1, upAxis: () => 'z', changed: () => {} });
  camera.setView('front');
  const fitted = cameraState(camera);
  // Panned and zoomed in, looking from the front.
  camera.setState({ ...fitted, target: [4, 0, 2], height: fitted.height / 3 });
  return { camera, steps: new HomeSteps(), fitted };
};

test('three clicks reset the orientation, then the position, then the zoom', () => {
  const { camera, steps, fitted } = setup();
  const before = cameraState(camera);
  assert.equal(steps.next(camera, home), 'orientation');
  assert.equal(steps.take(camera, home), 'orientation');
  let now = cameraState(camera);
  assert.deepEqual(now.direction, iso);
  assert.deepEqual(now.target, before.target, 'the pan is kept');
  assert.equal(now.height, before.height, 'the zoom is kept');

  assert.equal(steps.next(camera, home), 'position');
  assert.equal(steps.take(camera, home), 'position');
  now = cameraState(camera);
  assert.deepEqual(now.target, [0, 0, 0], 'the model is centred');
  assert.equal(now.height, before.height, 'the zoom is still kept');

  assert.equal(steps.next(camera, home), 'zoom');
  assert.equal(steps.take(camera, home), 'zoom');
  assert.equal(cameraState(camera).height, fitted.height);

  assert.equal(steps.next(camera, home), 'orientation', 'nothing left to do');
  assert.equal(steps.take(camera, home), null);
});

test('a move between clicks starts again; steps that change nothing are passed over', () => {
  const { camera, steps } = setup();
  steps.take(camera, home);
  // The user zooms: the orientation is still the home one, so the next click centres the model.
  camera.height *= 0.5;
  assert.equal(steps.next(camera, home), 'position');
  assert.equal(steps.take(camera, home), 'position');
  // The user turns the view: the next click starts with the orientation again.
  camera.setView('top', { fit: false });
  assert.equal(steps.take(camera, home), 'orientation');
  // The model was centred before the turn, so the next click goes straight to the zoom.
  assert.equal(steps.take(camera, home), 'zoom');
});

test('a move of the target along the view, as the controls make after each input, is no move', () => {
  const view = { direction: iso, up: home.up, target: [1, 2, 3] as const, height: 10 };
  const deeper = {
    ...view,
    target: view.target.map((v, i) => v + 7 * iso[i]) as [number, number, number],
  };
  assert.ok(sameView(view, deeper));
  assert.ok(!sameView(view, { ...view, target: [1.1, 2, 3] }));
  assert.ok(!sameView(view, { ...view, height: 10.1 }));
});
