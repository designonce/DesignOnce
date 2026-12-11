// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The controls run Cinema's navigation (`navigation.ts`); these tests check its key table through
// the viewer's Controls.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { sphereInsideViewport } from '../../src/core/box-viewport.ts';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { namedView } from '../../src/core/navigation.ts';
import { defaultOptions } from '../../src/core/options.ts';
import { project } from '../../src/core/projection.ts';
import { Controls } from './action-controls.ts';

const options = {
  orbitSensitivity: 1,
  orbitPivot: 'viewCenter' as 'auto' | 'viewCenter' | 'modelCenter',
  modelClickPivot: false,
  zoomToCursor: true,
  minHeight: 1,
  maxHeight: 1000,
  zoomOutLimit: 0.01,
  panLimit: 4,
  navigationAnimation: 0,
  upAxis: 'z' as const,
  motionSmoothing: 'none' as 'none' | 'light' | 'full',
};

const setup = (
  overrides: Partial<typeof options> = {},
  centreHit: [number, number, number] | null | (() => [number, number, number] | null) = null,
  cursorHit: (x: number, y: number) => [number, number, number] | null = () => null,
) => {
  let box: {
    min: readonly [number, number, number];
    max: readonly [number, number, number];
  } | null = {
    min: [-5, -5, -5],
    max: [5, 5, 5],
  };
  const camera = new Camera();
  camera.attach({
    bounds: () => box,
    aspect: () => 1,
    upAxis: () => 'z',
    changed: () => {},
  });
  camera.setView('front');
  const controls = new Controls(camera, {
    viewport: () => ({ width: 100, height: 100 }),
    options: () => ({ ...options, ...overrides }),
    reducedMotion: () => false,
    pixelRatio: () => 1,
    bounds: () => box,
    centreHit: () => (typeof centreHit === 'function' ? centreHit() : centreHit),
    cursorHit,
    pivot: (point) => pivots.push(point),
  });
  const pivots: Array<[number, number, number] | null> = [];
  let now = 1000;
  const key = (k: string, shiftKey = false, repeat = false) => {
    now += 100;
    controls.handle({ type: 'keydown', key: k, shiftKey, repeat }, now);
  };
  const setBox = (next: typeof box) => {
    box = next;
  };
  return { camera, controls, key, pivots, setBox };
};

const angle = (a: readonly number[], b: readonly number[]) =>
  (Math.acos(Math.min(1, a[0] * b[0] + a[1] * b[1] + a[2] * b[2])) * 180) / Math.PI;
const near = (a: readonly number[], b: readonly number[], what: string) =>
  assert.ok(
    a.every((v, i) => Math.abs(v - b[i]) < 1e-9),
    `${what}: ${a} against ${b}`,
  );

test('arrows turn 5 degrees; Shift + arrows move the target a tenth of the height', () => {
  const { camera, key } = setup();
  const start = cameraState(camera);
  key('ArrowLeft');
  assert.ok(Math.abs(angle(camera.direction, start.direction) - 5) < 1e-9);
  assert.equal(camera.direction[2], 0);
  key('ArrowRight');
  key('ArrowUp');
  assert.ok(Math.abs(angle(camera.direction, start.direction) - 5) < 1e-9);
  assert.ok(camera.direction[2] > 0.05);
  key('ArrowDown');
  const before = cameraState(camera);
  const h = before.height;
  key('ArrowRight', true);
  near(
    camera.target.toArray(),
    [before.target[0] - 0.1 * h, before.target[1], before.target[2]],
    'Shift+Right',
  );
  key('ArrowUp', true);
  assert.ok(Math.abs(camera.target.z - (before.target[2] - 0.1 * h)) < 1e-9);
});

test('+ and - zoom by one step each way; 0 and Shift+H fit; 1 to 6 and I are named views', () => {
  const { camera, key } = setup();
  const fitted = camera.height;
  key('+');
  const plus = camera.height / fitted;
  key('0');
  assert.ok(Math.abs(camera.height - fitted) < 1e-9 * fitted);
  key('-');
  const minus = camera.height / fitted;
  // One 48 px wheel step each way: the height changes by the same fraction, up and down.
  assert.ok(plus !== 1 && Math.abs(plus - 1 + (minus - 1)) < 1e-9, `${plus} ${minus}`);
  key('H', true);
  assert.ok(Math.abs(camera.height - fitted) < 1e-9 * fitted);

  const names = ['front', 'back', 'right', 'left', 'top', 'bottom'] as const;
  key('+');
  const kept = cameraState(camera);
  names.forEach((name, i) => {
    key(String(i + 1));
    near(camera.direction, namedView(name, 'z').direction, name);
    assert.equal(camera.height, kept.height);
    near(camera.target.toArray(), kept.target, `${name} target`);
  });
  key('I');
  near(camera.direction, namedView('iso', 'z').direction, 'iso');
});

test('held keys repeat turns, but not views; Space spins; Escape stops', () => {
  const { camera, controls, key } = setup();
  const start = [...camera.direction];
  key('ArrowLeft', false, true);
  assert.ok(Math.abs(angle(camera.direction, start) - 5) < 1e-9);
  const dir = [...camera.direction];
  key('5', false, true);
  near(camera.direction, dir, 'a held 5');
  key(' ');
  assert.equal(controls.spin, true);
  controls.step(2000);
  controls.step(3000);
  // Spin is 30 degrees a second about the up axis.
  assert.ok(Math.abs(angle(camera.direction, dir) - 30) < 1e-6, `${angle(camera.direction, dir)}`);
  key('Escape');
  assert.equal(controls.spin, false);
  assert.equal(controls.running, false);
});

test('the wheel zooms about the cursor, within minHeight and maxHeight', () => {
  const { camera, controls } = setup({ minHeight: 5, maxHeight: 30 });
  // Looking along +y with z up on a 100 px square: right is +x.
  const world = (x: number, y: number) => {
    const s = camera.height / 100;
    return [camera.target.x + (x - 50) * s, camera.target.z + (50 - y) * s];
  };
  const before = world(80, 30);
  const h = camera.height;
  let now = 1000;
  controls.handle({ type: 'wheel', x: 80, y: 30, deltaY: -100 }, now);
  assert.ok(camera.height < h);
  near(world(80, 30), before, 'the point under the cursor');
  for (let i = 0; i < 60; i += 1) {
    now += 100;
    controls.handle({ type: 'wheel', x: 50, y: 50, deltaY: -100 }, now);
  }
  assert.equal(camera.height, 5);
  for (let i = 0; i < 60; i += 1) {
    now += 100;
    controls.handle({ type: 'wheel', x: 50, y: 50, deltaY: 100 }, now);
  }
  assert.equal(camera.height, 30);
});

test('a named view eases when navigation animation is on, and jumps when it is off', () => {
  const { camera, controls, key } = setup({ navigationAnimation: 200 });
  key('5');
  near(camera.direction, namedView('front', 'z').direction, 'not moved yet');
  assert.equal(controls.running, true);
  for (let t = 1116; t < 5000 && controls.step(t); t += 16) {
    // Each step moves the eased view on by 16 ms.
  }
  near(camera.direction, namedView('top', 'z').direction, 'top at the end');
  const jump = setup();
  jump.key('5');
  near(jump.camera.direction, namedView('top', 'z').direction, 'top at once');
});

/** Where a point is on the 100 px square view, in CSS pixels. */
const screen = (camera: Camera, p: readonly number[]) => {
  const { target, direction: d, up: u, height } = cameraState(camera);
  const right = [d[1] * u[2] - d[2] * u[1], d[2] * u[0] - d[0] * u[2], d[0] * u[1] - d[1] * u[0]];
  const o = p.map((v, i) => v - target[i]);
  const dot = (a: readonly number[], b: readonly number[]) =>
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  return [50 + (dot(o, right) * 100) / height, 50 - (dot(o, u) * 100) / height];
};

/** How far the model's centre, (0, 0, 0), is from the target along the view, in mm. */
const centreDepth = (camera: Camera) => {
  const { target, direction } = cameraState(camera);
  return -target.reduce((sum, v, i) => sum + v * direction[i], 0) / Math.hypot(...direction);
};

/** The time of the next drag, in ms; each drag is a second after the last. */
let dragClock = 1000;

/** Drags from the middle of the view: right orbits and middle pans. */
const orbit = (controls: Controls, button = 2) => {
  const pointer = {
    id: 1,
    device: 'mouse' as const,
    button,
    buttons: [1, 4, 2][button],
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  dragClock += 1000;
  controls.handle({ type: 'pointerdown', x: 50, y: 50, ...pointer }, dragClock);
  controls.handle({ type: 'pointermove', x: 60, y: 50, ...pointer }, dragClock + 16);
  controls.handle({ type: 'pointermove', x: 70, y: 50, ...pointer }, dragClock + 32);
  controls.handle({ type: 'pointerup', x: 70, y: 50, ...pointer, buttons: 0 }, dragClock + 48);
};

test("orbitPivot 'modelCenter' turns about the model's centre, and reports it while the orbit runs", () => {
  const { camera, controls, pivots } = setup({ orbitPivot: 'modelCenter' }, [3, -5, 2]);
  const start = cameraState(camera);
  orbit(controls);
  assert.ok(angle(camera.direction, start.direction) > 1, 'the view turned');
  assert.deepEqual(pivots, [[0, 0, 0], null]);
});

test("orbitPivot 'viewCenter' turns about the model's point at the middle of the view", () => {
  const hit: [number, number, number] = [3, -5, 2];
  const { camera, controls, pivots } = setup({}, hit);
  const before = screen(camera, hit);
  const start = cameraState(camera);
  orbit(controls);
  assert.ok(angle(camera.direction, start.direction) > 1, 'the view turned');
  assert.deepEqual(pivots, [hit, null]);
  // The pivot stays where it was on the screen.
  const after = screen(camera, hit);
  assert.ok(Math.hypot(after[0] - before[0], after[1] - before[1]) < 1e-6, `${before} ${after}`);
  // The orbit's end moves the target along the view to the depth of the model's centre (0, 0, 0).
  assert.ok(Math.abs(centreDepth(camera)) < 1e-9, `${centreDepth(camera)} mm off the centre`);
});

test("orbitPivot 'viewCenter' turns about the model's centre when the ray misses", () => {
  const { controls, pivots } = setup({}, null);
  orbit(controls);
  assert.deepEqual(pivots, [[0, 0, 0], null]);
});

test("a pan with 'viewCenter' shows where the next orbit would turn; with 'modelCenter' nothing", () => {
  const hit: [number, number, number] = [3, -5, 2];
  const view = setup({}, hit);
  orbit(view.controls, 1);
  assert.ok(view.pivots.length >= 2, `${JSON.stringify(view.pivots)}`);
  assert.deepEqual(view.pivots[0], hit);
  assert.equal(view.pivots.at(-1), null, 'gone when the pan ends');
  const model = setup({ orbitPivot: 'modelCenter' }, hit);
  orbit(model.controls, 1);
  assert.deepEqual(model.pivots, []);
});

test('modelClickPivot turns about the point pressed; off the model, orbitPivot decides', () => {
  const under: [number, number, number] = [1, -5, 1];
  const centre: [number, number, number] = [3, -5, 2];
  const pressed: number[][] = [];
  const on = setup({ modelClickPivot: true }, centre, (x, y) => {
    pressed.push([x, y]);
    return under;
  });
  orbit(on.controls);
  assert.deepEqual(pressed, [[50, 50]], 'one pick, at the press');
  assert.deepEqual(on.pivots, [under, null]);
  const missView = setup({ modelClickPivot: true }, centre);
  orbit(missView.controls);
  assert.deepEqual(missView.pivots, [centre, null], "'viewCenter': the point at the middle");
  const missModel = setup({ modelClickPivot: true, orbitPivot: 'modelCenter' }, centre);
  orbit(missModel.controls);
  assert.deepEqual(missModel.pivots, [[0, 0, 0], null], "'modelCenter': the model's centre");
});

test('auto is the default; a fully visible sphere pivots at its centre, including on a pan', () => {
  assert.equal(defaultOptions.orbitPivot, 'auto');
  const { controls, pivots, camera } = setup({ orbitPivot: 'auto' }, [3, -5, 2]);
  camera.height = 40;
  orbit(controls);
  assert.deepEqual(pivots, [[0, 0, 0], null]);
  pivots.length = 0;
  orbit(controls, 1);
  assert.deepEqual(pivots, [[0, 0, 0], null]);
});

test('six separate default right orbits preserve the model centre or held point in both projections', () => {
  const box = { min: [10, -5, -3], max: [20, 5, 3] } as const;
  const centre = [15, 0, 0] as const;
  const held: [number, number, number] = [12, -5, 0];
  const viewport = { width: 100, height: 100 };
  for (const projection of ['orthographic', 'perspective'] as const) {
    for (const fits of [true, false]) {
      for (const smoothing of ['none', 'light'] as const) {
        const { camera, controls, setBox, pivots } = setup(
          { ...defaultOptions, motionSmoothing: smoothing, navigationAnimation: 0 },
          held,
        );
        setBox(box);
        camera.projection = projection;
        camera.target.set(12, 0, 0);
        camera.height = fits ? 60 : 8;
        const point = fits ? centre : held;
        assert.equal(
          sphereInsideViewport(box, cameraState(camera), viewport),
          fits,
          `${projection} ${fits}: height ${camera.height}`,
        );
        const before = project(cameraState(camera), viewport, point);
        const starts = [
          [20, 30],
          [70, 60],
          [35, 80],
          [85, 25],
          [45, 50],
          [65, 75],
        ];
        starts.forEach(([x, y], index) => {
          const now = 30000 + index * 2000;
          const pointer = {
            id: 1,
            device: 'mouse' as const,
            button: 2,
            buttons: 2,
            shiftKey: false,
            ctrlKey: false,
            altKey: false,
            metaKey: false,
          };
          controls.handle({ type: 'pointerdown', x, y, ...pointer }, now);
          controls.handle({ type: 'pointermove', x: x + 8, y: y + 5, ...pointer }, now + 16);
          controls.handle({ type: 'pointermove', x: x + 16, y: y + 10, ...pointer }, now + 32);
          controls.handle(
            { type: 'pointerup', x: x + 16, y: y + 10, ...pointer, buttons: 0 },
            now + 48,
          );
          for (let frame = 1; controls.running && frame < 500; frame++)
            controls.step(now + 48 + frame * 16);
          assert.equal(controls.running, false, `${projection} ${fits} ${smoothing}: settled`);
          const after = project(cameraState(camera), viewport, point);
          const drift = Math.hypot(after.x - before.x, after.y - before.y);
          assert.ok(
            drift < 1e-5,
            `${projection} ${fits} ${smoothing} orbit ${index + 1}: ${drift} px (${before.x},${before.y} to ${after.x},${after.y})`,
          );
        });
        assert.equal(pivots.filter((p) => p !== null).length, 6, 'six separate orbit pivots');
      }
    }
  }
});

test('auto uses the centre hit when the bounding sphere leaves the viewport', () => {
  const hit: [number, number, number] = [3, -5, 2];
  const { controls, pivots, camera } = setup({ orbitPivot: 'auto' }, hit);
  camera.height = 8;
  orbit(controls);
  assert.deepEqual(pivots, [hit, null]);
});

test('auto uses the camera target when there is no model', () => {
  const { camera, controls, pivots, setBox } = setup({ orbitPivot: 'auto' });
  setBox(null);
  const state = cameraState(camera);
  camera.setState({ ...state, target: [2, 3, 4] });
  orbit(controls);
  assert.deepEqual(pivots, [[2, 3, 4], null]);
  pivots.length = 0;
  orbit(controls, 1);
  assert.deepEqual(pivots[0], [2, 3, 4], 'pan rings show the next orbit pivot');
});

test('click pivot wins over auto even when the whole box fits', () => {
  const hit: [number, number, number] = [1, -5, 2];
  const { controls, pivots, camera } = setup(
    { orbitPivot: 'auto', modelClickPivot: true },
    null,
    () => hit,
  );
  camera.height = 40;
  orbit(controls);
  assert.deepEqual(pivots, [hit, null]);
});

test('sphereInsideViewport checks the radius and projected offset, even for a rotated camera', () => {
  const { camera } = setup();
  camera.height = 20;
  const state = cameraState(camera);
  const box = { min: [-5, -5, -5], max: [5, 5, 5] } as const;
  const viewport = { width: 100, height: 100 };
  assert.equal(sphereInsideViewport(box, state, viewport), true);
  assert.equal(sphereInsideViewport(box, { ...state, height: 16 }, viewport), false);
  assert.equal(sphereInsideViewport(box, { ...state, target: [2, 0, 0] }, viewport), false);
  const rotated = { ...state, direction: [1, 1, 0] as [number, number, number] };
  assert.equal(sphereInsideViewport(box, rotated, viewport), true);
  assert.equal(sphereInsideViewport(box, { ...rotated, target: [2, -2, 0] }, viewport), false);
  assert.equal(sphereInsideViewport(box, state, { width: 0, height: 100 }), false);
});

test('auto keeps its sphere choice across orbits and changes it after a zoom or pan', () => {
  const hit: [number, number, number] = [3, -5, 2];
  const { camera, controls, pivots } = setup({ orbitPivot: 'auto' }, hit);
  camera.height = 20;
  orbit(controls);
  orbit(controls);
  assert.deepEqual(pivots, [[0, 0, 0], null, [0, 0, 0], null]);
  camera.height = 8;
  pivots.length = 0;
  orbit(controls);
  // Even if the sphere now fits after the orbit, the centre-hit choice persists.
  camera.height = 40;
  orbit(controls);
  assert.deepEqual(pivots, [hit, null, [0, 0, 0], null]);
  camera.height = 8;
  pivots.length = 0;
  orbit(controls, 1);
  assert.deepEqual(pivots[0], hit);
});

test('auto keeps a centre hit when orbiting brings the sphere fully on screen', () => {
  const hit: [number, number, number] = [2, -5, 0];
  const { camera, controls, pivots } = setup({ orbitPivot: 'auto' }, hit);
  camera.setState({ ...cameraState(camera), target: [2, 0, 0], height: 20 });
  const box = { min: [-5, -5, -5], max: [5, 5, 5] } as const;
  assert.equal(sphereInsideViewport(box, cameraState(camera), { width: 100, height: 100 }), false);
  const pointer = {
    id: 1,
    device: 'mouse' as const,
    button: 2,
    buttons: 2,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  controls.handle({ type: 'pointerdown', x: 50, y: 50, ...pointer }, 10000);
  controls.handle({ type: 'pointermove', x: -80, y: 50, ...pointer }, 10016);
  controls.handle({ type: 'pointerup', x: -80, y: 50, ...pointer, buttons: 0 }, 10032);
  assert.equal(sphereInsideViewport(box, cameraState(camera), { width: 100, height: 100 }), true);
  orbit(controls);
  assert.deepEqual(pivots, [hit, null, hit, null]);
  controls.handle({ type: 'wheel', x: 50, y: 50, deltaY: 100 }, 20000);
  orbit(controls);
  assert.deepEqual(pivots.slice(-2), [[0, 0, 0], null]);
});

test('auto switches to view centre when zoomed beyond the fitted sphere height', () => {
  const hit: [number, number, number] = [3, -5, 2];
  const { camera, controls, pivots } = setup({ orbitPivot: 'auto' }, hit);
  const fitted = camera.height;
  orbit(controls);
  camera.height = fitted / 1.2;
  orbit(controls);
  assert.deepEqual(pivots, [[0, 0, 0], null, hit, null]);
});

/** Leaves the target 7 mm off the model's centre along the view, as an orbit about a surface can. */
const offCentre = (camera: Camera) => {
  const state = cameraState(camera);
  const target = state.direction.map((v, i) => state.target[i] + 7 * v) as [number, number, number];
  camera.setState({ ...state, target });
};

test('after a pan, a wheel zoom or a key, the target is back at the depth of the model centre', () => {
  for (const input of ['pan', 'wheel', 'key'] as const) {
    const { camera, controls, key } = setup({}, [3, -5, 2]);
    offCentre(camera);
    if (input === 'pan') {
      orbit(controls, 1);
    } else if (input === 'wheel') {
      controls.handle({ type: 'wheel', x: 50, y: 50, deltaY: -100 }, 3000);
    } else {
      key('ArrowLeft');
    }
    assert.ok(Math.abs(centreDepth(camera)) < 1e-9, `${input}: ${centreDepth(camera)} mm off`);
  }
});

test('settling the camera depth does not move anything on the screen', () => {
  const { camera, controls } = setup();
  offCentre(camera);
  const corners = [-5, 5].flatMap((x) => [-5, 5].flatMap((y) => [-5, 5].map((z) => [x, y, z])));
  const before = corners.map((p) => screen(camera, p));
  controls.action({ type: 'stopMotion', payload: undefined }, 3000);
  assert.ok(Math.abs(centreDepth(camera)) < 1e-9, 'reset');
  corners.forEach((p, i) => {
    near(screen(camera, p), before[i], `corner ${p}`);
  });
});

test("'viewCenter' keeps its pivot between orbits; a pan moves it; a change to the model drops it", () => {
  const first: [number, number, number] = [3, -5, 2];
  const second: [number, number, number] = [-2, -5, 1];
  let middle = first;
  const { controls, pivots, setBox } = setup({}, () => middle);
  orbit(controls);
  // The view turned, so the middle of the view is now on another part of the model.
  middle = second;
  orbit(controls);
  assert.deepEqual(pivots, [first, null, first, null], 'the second orbit keeps the first point');
  pivots.length = 0;
  orbit(controls, 1);
  assert.deepEqual(pivots.at(0), second, 'the pan shows the new point');
  pivots.length = 0;
  orbit(controls);
  assert.deepEqual(pivots, [second, null], 'after the pan, orbits turn about the new point');
  pivots.length = 0;
  middle = first;
  setBox({ min: [-6, -6, -6], max: [6, 6, 6] });
  orbit(controls);
  assert.deepEqual(pivots, [first, null], 'a changed model takes the point at the middle again');
});
