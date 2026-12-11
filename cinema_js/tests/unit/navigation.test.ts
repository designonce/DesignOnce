// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Replay scripted input through the camera resolver and Navigation.action against Cinema's
// `camera_motion`: `navigation-cases.json` holds its recorded replies (orbit, pan, roll, wheel,
// keys, named views, two fingers, spin) and the named views of both up axes.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import type { CameraState } from '../../src/core/camera.ts';
import type { InputEvent } from '../../src/core/input.ts';
import { type NavigationView, namedView } from '../../src/core/navigation.ts';
import type { ViewName } from '../../src/core/views.ts';
import { NavigationInput as Navigation } from './action-controls.ts';

type Reply = {
  camera: CameraState | null;
  moving: boolean;
  pivot: number[] | null;
  panning: boolean;
};
type Scenario = {
  name: string;
  camera: CameraState;
  view: Omit<NavigationView, 'camera' | 'bounds'> & { bounds: [number[], number[]] | null };
  events: Array<InputEvent | { step: number }>;
  replies: Array<{ now: number; reply: Reply }>;
};
const cases = JSON.parse(
  readFileSync(new URL('./navigation-cases.json', import.meta.url), 'utf8'),
) as {
  scenarios: Scenario[];
  views: Record<'z' | 'y', Record<ViewName, { direction: number[]; up: number[] }>>;
};

const close = (a: readonly number[] | null, b: readonly number[] | null, what: string) => {
  if (a === null || b === null) {
    assert.equal(a, b, what);
    return;
  }
  assert.ok(
    a.every((v, i) => Math.abs(v - b[i]) < 1e-9),
    `${what}: ${a} against Cinema's ${b}`,
  );
};

/**
 * Where Cinema JS differs from Cinema on purpose, by scenario and event: the event is not compared,
 * and the test goes on from Cinema's camera. The tests below check what Cinema JS does instead.
 */
const DIFFERENCES: Record<string, { events: number[]; why: string }> = {
  'wheel zoom without zoom to cursor': {
    events: [0],
    why: "zoomToCursor never reached Cinema's zoom anchor; here false zooms about the middle",
  },
  'touch pair: pan, pinch, twist': {
    events: [7, 8],
    why: "when one finger of two lifts, Cinema turns the other into a touch orbit; Cinema JS's controls end both and go on with a one-finger mouse drag (controls.ts)",
  },
  'keys turn, pan and zoom': {
    events: [9, 10, 11],
    why: "in Cinema's default zoom law + zooms out; here + zooms in, as Cinema's own key spec says",
  },
};

for (const scenario of cases.scenarios.filter(
  (scenario) => scenario.name !== 'inertia after a flick',
)) {
  test(`as Cinema with select bindings: ${scenario.name}`, () => {
    const navigation = new Navigation();
    let camera = scenario.camera;
    const { bounds, ...rest } = scenario.view;
    const view = (): NavigationView => ({
      ...rest,
      camera,
      bounds: bounds && {
        min: bounds[0] as [number, number, number],
        max: bounds[1] as [number, number, number],
      },
    });
    scenario.events.forEach((event, i) => {
      const { now, reply: want } = scenario.replies[i];
      // The native recording uses the old mouse layout. Replay each camera intent
      // with select's right orbit, Shift+right roll and middle pan bindings.
      const mapped =
        'device' in event && event.device === 'mouse' && 'button' in event
          ? {
              ...event,
              button: [2, 2, 1][event.button],
              buttons:
                event.buttons === 1
                  ? 2
                  : event.buttons === 2
                    ? 4
                    : event.buttons === 4
                      ? 2
                      : event.buttons,
              shiftKey: event.button === 1 || event.shiftKey,
            }
          : event;
      const got =
        'step' in mapped ? navigation.step(now, view()) : navigation.handle(mapped, view(), now);
      const what = `${scenario.name}, event ${i} (${JSON.stringify(event)})`;
      if (DIFFERENCES[scenario.name]?.events.includes(i)) {
        camera = want.camera ?? camera;
        return;
      }
      assert.equal(got.camera === null, want.camera === null, `${what}: camera changed`);
      if (got.camera && want.camera) {
        close(got.camera.direction, want.camera.direction, `${what} direction`);
        close(got.camera.up, want.camera.up, `${what} up`);
        close(got.camera.target, want.camera.target, `${what} target`);
        assert.ok(Math.abs(got.camera.height - want.camera.height) < 1e-9, `${what} height`);
        camera = got.camera;
      }
      assert.equal(got.moving, want.moving, `${what}: moving`);
      assert.equal(got.panning, want.panning, `${what}: panning`);
      close(got.pivot, want.pivot, `${what} pivot`);
    });
  });
}

test("the 27 named views are Cinema's, with Z or Y up", () => {
  for (const axis of ['z', 'y'] as const) {
    for (const [name, want] of Object.entries(cases.views[axis])) {
      const got = namedView(name as ViewName, axis);
      close(got.direction, want.direction, `${axis} ${name} direction`);
      close(got.up, want.up, `${axis} ${name} up`);
    }
  }
});

test('without zoomToCursor the wheel zooms about the middle; + zooms in and - out', () => {
  const view: NavigationView = {
    camera: { direction: [0, 1, 0], up: [0, 0, 1], target: [5, 0, 10], height: 60 },
    width: 400,
    height: 300,
    upAxis: 'z',
    reducedMotion: false,
    bounds: null,
    orbitSensitivity: 1,
    zoomToCursor: false,
    minHeight: 0.5,
    maxHeight: 400,
    navigationAnimation: 0,
    pivotHit: null,
  };
  const navigation = new Navigation();
  const wheel = navigation.handle({ type: 'wheel', x: 300, y: 80, deltaY: -100 }, view, 1000);
  assert.deepEqual(wheel.camera?.target, [5, 0, 10]);
  assert.ok((wheel.camera?.height ?? 0) < 60);
  const key = (k: string) =>
    navigation.handle({ type: 'keydown', key: k, shiftKey: false, repeat: false }, view, 1000)
      .camera?.height ?? 0;
  assert.ok(key('+') < 60, 'plus zooms in');
  assert.ok(key('-') > 60, 'minus zooms out');
});

test('orbitSensitivity scales the turn of a drag', () => {
  const turn = (orbitSensitivity: number) => {
    const view: NavigationView = {
      camera: { direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 60 },
      width: 400,
      height: 300,
      upAxis: 'z',
      reducedMotion: false,
      bounds: null,
      orbitSensitivity,
      zoomToCursor: true,
      minHeight: 0.5,
      maxHeight: 400,
      navigationAnimation: 0,
      pivotHit: null,
    };
    const navigation = new Navigation();
    const pointer = {
      id: 1,
      device: 'mouse' as const,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    };
    navigation.handle({ type: 'pointerdown', x: 200, y: 150, ...pointer }, view, 1000);
    const moved = navigation.handle(
      { type: 'pointermove', x: 250, y: 150, ...pointer },
      view,
      1010,
    );
    return Math.atan2(moved.camera?.direction[0] ?? 0, moved.camera?.direction[1] ?? 1);
  };
  assert.ok(Math.abs(turn(2) - 2 * turn(1)) < 1e-12, `${turn(2)} against ${turn(1)}`);
});
