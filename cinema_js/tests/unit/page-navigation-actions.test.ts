// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { PageNavigation } from '../../src/api/navigation.ts';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { defaultOptions } from '../../src/core/options.ts';

const originalClock = performance.now;
const originalMatchMedia = globalThis.matchMedia;

test('keyboard and widget actions have separate durations and respect reduced motion', () => {
  try {
    performance.now = () => 1000;
    for (const reduced of [false, true]) {
      globalThis.matchMedia = () => ({ matches: reduced }) as MediaQueryList;
      for (const smoothing of ['none', 'light', 'full'] as const) {
        const camera = new Camera();
        const port = new FakeRenderer();
        const options = { ...defaultOptions, motionSmoothing: smoothing, navigationAnimation: 1 };
        const nav = new PageNavigation({
          camera,
          port,
          options: () => options,
          bounds: () => null,
          beforePick: () => {},
        });
        nav.action({ type: 'setView', payload: { view: 'front', transition: 'keyboard' } }, 1000);
        const start = cameraState(camera).direction;
        port.tick(1100);
        const middle = cameraState(camera).direction;
        port.tick(1200);
        const end = cameraState(camera).direction;
        if (reduced) assert.deepEqual(start, end);
        else {
          assert.notDeepEqual(start, end);
          assert.notDeepEqual(middle, end);
        }
        assert.deepEqual(
          end.map((value) => value + 0),
          [0, 1, 0],
        );
        const target = { ...cameraState(camera), direction: [1, 0, 0] as [number, number, number] };
        nav.action({ type: 'moveCamera', payload: { camera: target, transition: 'widget' } }, 1200);
        const duration = reduced ? 0 : { none: 0, light: 300, full: 550 }[smoothing];
        if (duration) {
          assert.deepEqual(
            cameraState(camera).direction.map((value) => value + 0),
            [0, 1, 0],
          );
          port.tick(1200 + duration / 2);
          assert.notDeepEqual(cameraState(camera).direction, target.direction);
          port.tick(1200 + duration);
        }
        assert.ok(
          cameraState(camera).direction.every(
            (value, index) => Math.abs(value - target.direction[index]) < 1e-12,
          ),
        );
        nav.dispose();
      }
    }
  } finally {
    performance.now = originalClock;
    globalThis.matchMedia = originalMatchMedia;
  }
});

test('keyboard transition is immediate when navigation animation is disabled', () => {
  const camera = new Camera();
  const port = new FakeRenderer();
  const options = { ...defaultOptions, navigationAnimation: 0, motionSmoothing: 'full' as const };
  const nav = new PageNavigation({
    camera,
    port,
    options: () => options,
    bounds: () => null,
    beforePick: () => {},
  });
  nav.action({ type: 'setView', payload: { view: 'front', transition: 'keyboard' } }, 1000);
  assert.deepEqual(
    cameraState(camera).direction.map((value) => value + 0),
    [0, 1, 0],
  );
  nav.dispose();
});

test('a cube view cancels queued wheel smoothing before its first frame', () => {
  const camera = new Camera();
  const port = new FakeRenderer();
  const options = { ...defaultOptions, motionSmoothing: 'full' as const };
  const nav = new PageNavigation({
    camera,
    port,
    options: () => options,
    bounds: () => null,
    beforePick: () => {},
  });
  nav.action(
    {
      type: 'zoom',
      payload: {
        at: [50, 50],
        delta: -300,
        policy: {
          orbitGain: 0.003,
          wheelGain: 1,
          smoothing: 'configured',
          stopEasingOnPress: true,
        },
      },
    },
    1000,
  );
  const target = { ...cameraState(camera), direction: [0, 0, -1] as [number, number, number] };
  nav.action({ type: 'moveCamera', payload: { camera: target, transition: 'widget' } }, 1001);
  for (let frame = 1; frame <= 100; frame++) port.tick(1001 + frame * 16);
  assert.equal(camera.height, target.height, 'old wheel cannot zoom the new cube view');
  nav.dispose();
});

test('cube widget action keeps world-Z orientation with either up axis', () => {
  for (const upAxis of ['z', 'y'] as const) {
    const camera = new Camera();
    const port = new FakeRenderer();
    const options = { ...defaultOptions, upAxis, motionSmoothing: 'none' as const };
    const nav = new PageNavigation({
      camera,
      port,
      options: () => options,
      bounds: () => null,
      beforePick: () => {},
    });
    nav.action(
      {
        type: 'moveCamera',
        payload: {
          camera: { ...cameraState(camera), direction: [0, 0, -1], up: [0, 1, 0] },
          transition: 'widget',
        },
      },
      1000,
    );
    assert.deepEqual(cameraState(camera).direction, [0, 0, -1]);
    assert.deepEqual(cameraState(camera).up, [0, 1, 0]);
    nav.action({ type: 'setView', payload: { view: 'top', transition: 'keyboard' } }, 1100);
    port.tick(1300);
    assert.deepEqual(
      cameraState(camera).direction.map((value) => value + 0),
      upAxis === 'z' ? [0, 0, -1] : [0, -1, 0],
    );
    nav.dispose();
  }
});
