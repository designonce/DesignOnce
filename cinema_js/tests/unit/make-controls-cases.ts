// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Writes `controls-cases.json`: scripted input given to Cinema JS's `Controls`, `HomeSteps` and
// `CameraMoves`, and the camera after each action. The Rust crate `viewer_navigation` replays the
// same scripts and compares (`viewer_navigation/tests/parity.rs`, in Cinema's tree);
// `controls-cases.test.ts` checks that the file is what this script writes now.
//
//   node tests/unit/make-controls-cases.ts
//
// The host is a fixed box in a fixed viewport. Its centre and cursor hits are where a line along
// the view direction, through the target or through the cursor's point on the target's plane,
// first meets the box.

import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { Camera, type CameraState, type CameraValues, cameraState } from '../../src/core/camera.ts';
import { CameraMoves } from '../../src/core/camera-moves.ts';
import { Controls, type InputEvent, type PointerInput } from '../../src/core/controls.ts';
import { type HomeStep, HomeSteps } from '../../src/core/home.ts';
import { namedView } from '../../src/core/navigation.ts';
import { pixelRay } from '../../src/core/projection.ts';
import type { MotionSmoothing } from '../../src/core/smoothing.ts';
import type { HeightLimits } from '../../src/core/view-limits.ts';
import type { Box, ViewName } from '../../src/core/views.ts';

type V3 = [number, number, number];

export type Options = {
  orbitSensitivity: number;
  orbitPivot: 'auto' | 'viewCenter' | 'modelCenter';
  modelClickPivot: boolean;
  zoomToCursor: boolean;
  minHeight: number;
  maxHeight: number;
  zoomOutLimit: number;
  panLimit: number;
  navigationAnimation: number;
  upAxis: 'z' | 'y';
  motionSmoothing: MotionSmoothing;
};

export type ControlsAction =
  | { event: InputEvent; now: number }
  | { step: number }
  | { stop: true }
  | { spin: boolean }
  | { box: Box | null }
  | { limits: true };

type ControlsScript = {
  name: string;
  viewport: { width: number; height: number };
  pixelRatio: number;
  reducedMotion: boolean;
  options: Options;
  box: Box | null;
  /** The named view the camera starts at, fitted to the box. */
  view: ViewName;
  lens?: CameraValues;
  actions: ControlsAction[];
};

export type ControlsRecord = {
  camera: CameraState;
  running: boolean;
  spin: boolean;
  /** The pivot callbacks during the action. */
  pivots: Array<V3 | null>;
  /** What `step` or `limits` returned. */
  result?: boolean | HeightLimits | null;
};

export type ControlsCase = Omit<ControlsScript, 'view'> & {
  camera: CameraState;
  records: ControlsRecord[];
};

export type MovesAction =
  | { to: CameraState; duration: number; now: number }
  | { frame: number }
  | { set: CameraState }
  | { finish: true }
  /** As the viewer's `home()`: finish the move, then take a home step as a move of `duration`. */
  | { home: number; duration: number }
  /** As the viewer's `homeStep()`: the next step, from where the running move ends. */
  | { homeStep: true };

type MovesScript = {
  name: string;
  viewport: { width: number; height: number };
  upAxis: 'z' | 'y';
  box: Box | null;
  view: ViewName;
  lens?: CameraValues;
  actions: MovesAction[];
};

export type MovesRecord = {
  camera: CameraState;
  end: CameraState | null;
  /** What `frame`, `home` or `homeStep` returned. */
  result?: boolean | HomeStep | null;
};

export type MovesCase = Omit<MovesScript, 'view'> & {
  camera: CameraState;
  home: { direction: V3; up: V3 };
  records: MovesRecord[];
};

/** Where a line through `origin` along `d` first meets `box`; `null` when it misses. */
function lineHit(box: Box, origin: readonly number[], d: readonly number[]): V3 | null {
  let near = Number.NEGATIVE_INFINITY;
  let far = Number.POSITIVE_INFINITY;
  for (let i = 0; i < 3; i += 1) {
    if (d[i] === 0) {
      if (origin[i] < box.min[i] || origin[i] > box.max[i]) {
        return null;
      }
      continue;
    }
    const a = (box.min[i] - origin[i]) / d[i];
    const b = (box.max[i] - origin[i]) / d[i];
    near = Math.max(near, Math.min(a, b));
    far = Math.min(far, Math.max(a, b));
  }
  if (near > far) {
    return null;
  }
  return [origin[0] + d[0] * near, origin[1] + d[1] * near, origin[2] + d[2] * near];
}

/** The world point under a canvas point, on the plane through the target. */
function cursorPoint(
  state: CameraState,
  viewport: { width: number; height: number },
  x: number,
  y: number,
): V3 {
  const d = state.direction;
  const u = state.up;
  const r = [d[1] * u[2] - d[2] * u[1], d[2] * u[0] - d[0] * u[2], d[0] * u[1] - d[1] * u[0]];
  const length = Math.sqrt(r[0] * r[0] + r[1] * r[1] + r[2] * r[2]);
  const right = [r[0] / length, r[1] / length, r[2] / length];
  const up = [
    right[1] * d[2] - right[2] * d[1],
    right[2] * d[0] - right[0] * d[2],
    right[0] * d[1] - right[1] * d[0],
  ];
  const sx = ((x - viewport.width / 2) * state.height) / viewport.height;
  const sy = ((viewport.height / 2 - y) * state.height) / viewport.height;
  return [0, 1, 2].map((i) => state.target[i] + right[i] * sx + up[i] * sy) as V3;
}

const OPTIONS: Options = {
  orbitSensitivity: 1,
  orbitPivot: 'viewCenter',
  modelClickPivot: false,
  zoomToCursor: true,
  minHeight: 0.01,
  maxHeight: 10000,
  zoomOutLimit: 0.01,
  panLimit: 4,
  navigationAnimation: 0,
  upAxis: 'z',
  motionSmoothing: 'none',
};

const BOX: Box = { min: [-5, -10, -2], max: [15, 10, 22] };
const VIEWPORT = { width: 400, height: 300 };

const KEYS = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };

function pointer(
  type: PointerInput['type'],
  x: number,
  y: number,
  now: number,
  button = 0,
  id = 1,
  device: PointerInput['device'] = 'mouse',
): ControlsAction {
  return { event: { type, id, device, x, y, button, ...KEYS }, now };
}

const finger = (type: PointerInput['type'], id: number, x: number, y: number, now: number) =>
  pointer(type, x, y, now, 0, id, 'touch');

const wheel = (x: number, y: number, deltaY: number, now: number): ControlsAction => ({
  event: { type: 'wheel', x, y, deltaY },
  now,
});

const key = (k: string, now: number, shiftKey = false, repeat = false): ControlsAction => ({
  event: { type: 'keydown', key: k, shiftKey, repeat },
  now,
});

/** `count` frames `dt` ms apart from `start`. */
const frames = (start: number, count: number, dt = 16): ControlsAction[] =>
  Array.from({ length: count }, (_, i) => ({ step: start + i * dt }));

/**
 * A mouse drag from `from` to `to` in `count` moves `dt` ms apart, starting at `start`; with
 * `smoothed`, a frame after each move and frames after the release.
 */
function drag(
  button: number,
  from: [number, number],
  to: [number, number],
  start: number,
  { count = 6, dt = 16, smoothed = false, id = 1 } = {},
): ControlsAction[] {
  const actions: ControlsAction[] = [pointer('pointerdown', from[0], from[1], start, button, id)];
  for (let i = 1; i <= count; i += 1) {
    const x = from[0] + ((to[0] - from[0]) * i) / count;
    const y = from[1] + ((to[1] - from[1]) * i) / count;
    actions.push(pointer('pointermove', x, y, start + i * dt, button, id));
    if (smoothed) {
      actions.push({ step: start + i * dt + 8 });
    }
  }
  const end = start + (count + 1) * dt;
  actions.push(pointer('pointerup', to[0], to[1], end, button, id));
  if (smoothed) {
    actions.push(...frames(end + 4, 20));
  }
  return actions;
}

const script = (
  name: string,
  actions: ControlsAction[],
  overrides: Partial<Omit<ControlsScript, 'name' | 'actions' | 'options'>> & {
    options?: Partial<Options>;
  } = {},
): ControlsScript => ({
  name,
  viewport: VIEWPORT,
  pixelRatio: 1,
  reducedMotion: false,
  box: BOX,
  view: 'iso',
  ...overrides,
  options: { ...OPTIONS, ...overrides.options },
  actions,
});

/** Two fingers: down, a pan with a pinch and a twist, one lifted, the other dragged on and up. */
function touchGesture(smoothed: boolean): ControlsAction[] {
  const after = (t: number) => (smoothed ? [{ step: t + 8 }] : []);
  const actions: ControlsAction[] = [
    finger('pointerdown', 7, 180, 140, 1000),
    finger('pointermove', 7, 190, 150, 1016),
    ...after(1016),
    finger('pointermove', 7, 205, 160, 1032),
    ...after(1032),
    finger('pointerdown', 3, 260, 120, 1048),
    // A third finger is left out.
    finger('pointerdown', 9, 300, 200, 1050),
    finger('pointermove', 9, 310, 210, 1052),
    finger('pointerup', 9, 310, 210, 1054),
  ];
  let t = 1064;
  for (let i = 1; i <= 6; i += 1) {
    // The midpoint pans, the spread grows and the pair turns.
    const angle = 0.05 * i;
    const spread = 60 + 8 * i;
    const cx = 232 + 4 * i;
    const cy = 140 - 3 * i;
    const dx = (Math.cos(angle) * spread) / 2;
    const dy = (Math.sin(angle) * spread) / 2;
    actions.push(finger('pointermove', 7, cx - dx, cy - dy, t));
    actions.push(finger('pointermove', 3, cx + dx, cy + dy, t + 1));
    actions.push(...after(t + 1));
    t += 16;
  }
  // A move under the spread threshold: no pinch, only a pan.
  actions.push(finger('pointermove', 3, 290.5, 138, t));
  actions.push(...after(t));
  t += 16;
  if (smoothed) {
    actions.push(...frames(t, 8));
    t += 8 * 16;
  }
  actions.push(finger('pointerup', 3, 290.5, 138, t));
  actions.push(...after(t));
  for (let i = 1; i <= 4; i += 1) {
    actions.push(finger('pointermove', 7, 200 - 10 * i, 120 + 6 * i, t + 16 * i));
    actions.push(...after(t + 16 * i));
  }
  t += 5 * 16;
  actions.push(finger('pointerup', 7, 160, 144, t));
  if (smoothed) {
    actions.push(...frames(t + 4, 20));
  }
  return actions;
}

const CONTROLS_SCRIPTS: ControlsScript[] = [
  script(
    'auto keeps the sphere centre across orbits and shows it on a pan',
    [
      ...drag(0, [200, 150], [230, 150], 1000),
      ...drag(0, [200, 150], [240, 160], 2000),
      ...drag(2, [200, 150], [210, 150], 3000),
    ],
    { options: { orbitPivot: 'auto' } },
  ),
  script(
    'auto keeps the centre hit across orbits after zooming inside the sphere',
    [
      wheel(200, 150, -16000, 1000),
      ...drag(0, [200, 150], [230, 150], 2000),
      ...drag(0, [200, 150], [260, 180], 3000),
      wheel(200, 150, 16000, 4000),
      ...drag(0, [200, 150], [230, 150], 5000),
    ],
    { options: { orbitPivot: 'auto' } },
  ),
  script(
    'auto click pivot takes priority over the sphere centre',
    [...drag(0, [200, 150], [230, 150], 1000)],
    { options: { orbitPivot: 'auto', modelClickPivot: true } },
  ),
  script('orbit drags about the held view centre', [
    ...drag(0, [200, 150], [260, 190], 1000),
    ...drag(0, [120, 100], [80, 60], 2000),
  ]),
  script('a pan moves the view centre the next orbit turns about', [
    ...drag(2, [200, 150], [120, 110], 1000),
    ...drag(0, [200, 150], [230, 150], 2000),
    // A pan that leaves the view centre off the model.
    ...drag(2, [200, 150], [-200, 150], 3000, { count: 3 }),
    ...drag(0, [200, 150], [200, 120], 4000, { count: 3 }),
  ]),
  script('roll with the middle button', [...drag(1, [200, 150], [280, 170], 1000)]),
  script('a move under the drag threshold, and a cancel', [
    pointer('pointerdown', 200, 150, 1000),
    pointer('pointermove', 202, 151, 1016),
    pointer('pointerup', 202, 151, 1032),
    pointer('pointerdown', 200, 150, 1100),
    pointer('pointermove', 230, 150, 1116),
    pointer('pointercancel', 230, 150, 1132),
  ]),
  script('two buttons at once', [
    pointer('pointerdown', 200, 150, 1000, 0),
    pointer('pointerdown', 200, 150, 1010, 2),
    pointer('pointermove', 230, 150, 1020, 2),
    pointer('pointerup', 230, 150, 1030, 2),
    pointer('pointermove', 240, 150, 1040, 0),
    pointer('pointerup', 240, 150, 1050, 0),
  ]),
  script(
    'model centre with model click pivot',
    [...drag(0, [200, 150], [240, 150], 1000), ...drag(0, [5, 5], [40, 30], 2000)],
    { options: { orbitPivot: 'modelCenter', modelClickPivot: true } },
  ),
  script('model centre without model click pivot', [...drag(0, [150, 100], [190, 140], 1000)], {
    options: { orbitPivot: 'modelCenter' },
  }),
  script(
    'view centre with model click pivot',
    [
      ...drag(0, [250, 120], [270, 150], 1000),
      ...drag(0, [5, 5], [40, 30], 2000),
      ...drag(0, [200, 150], [200, 180], 3000),
    ],
    { options: { modelClickPivot: true } },
  ),
  script('a change to the box drops the held pivot', [
    ...drag(0, [200, 150], [240, 150], 1000, { count: 3 }),
    { box: { min: [0, 0, 0], max: [4, 6, 8] } },
    ...drag(0, [200, 150], [240, 170], 2000, { count: 3 }),
    { box: null },
    ...drag(0, [200, 150], [220, 170], 3000, { count: 3 }),
    ...drag(2, [200, 150], [220, 170], 4000, { count: 3 }),
  ]),
  script('wheel about the cursor', [
    wheel(300, 80, -100, 1000),
    wheel(300, 80, -100, 1016),
    wheel(50, 250, 240, 1032),
    { limits: true },
  ]),
  script('wheel about the middle', [wheel(300, 80, -100, 1000), wheel(10, 20, 300, 1016)], {
    options: { zoomToCursor: false },
  }),
  script(
    'wheel to the height limits',
    [
      { limits: true },
      ...Array.from({ length: 40 }, (_, i) => wheel(260, 90, 400, 1000 + 16 * i)),
      { limits: true },
      ...Array.from({ length: 40 }, (_, i) => wheel(260, 90, -1900, 2000 + 16 * i)),
      { limits: true },
      wheel(200, 150, -3000, 3000),
    ],
    { pixelRatio: 2, options: { minHeight: 2, maxHeight: 500, zoomOutLimit: 0.05 } },
  ),
  script(
    'wheel with no zoom-out limit',
    [{ limits: true }, ...Array.from({ length: 12 }, (_, i) => wheel(200, 150, 800, 1000 + i))],
    { options: { zoomOutLimit: 0, maxHeight: 1e6 } },
  ),
  script('keys turn, pan, zoom and fit', [
    key('ArrowLeft', 1000),
    key('ArrowLeft', 1030, false, true),
    key('ArrowRight', 1060),
    key('ArrowUp', 1090),
    ...Array.from({ length: 20 }, (_, i) => key('ArrowUp', 1100 + i, false, true)),
    key('ArrowDown', 1200),
    key('ArrowLeft', 1210, true),
    key('ArrowRight', 1220, true),
    key('ArrowUp', 1230, true),
    key('ArrowDown', 1240, true),
    key('+', 1250),
    key('=', 1260),
    key('-', 1270),
    key('0', 1280),
    key('ArrowLeft', 1290, true),
    key('H', 1300, true),
    key('ArrowLeft', 1310, true),
    key('h', 1320, true),
    key('ArrowLeft', 1330, true),
    key('h', 1340),
    key('0', 1350, false, true),
    key('x', 1360),
  ]),
  script('named view keys at once', [
    ...['1', '2', '3', '4', '5', '6', 'i', 'I'].map((k, i) => key(k, 1000 + 10 * i)),
    key('1', 1100, false, true),
  ]),
  script(
    'named view keys eased',
    [
      key('3', 1000),
      ...frames(1010, 16),
      key('5', 2000),
      ...frames(2010, 4),
      // An input ends the eased view where it is.
      wheel(200, 150, -50, 2080),
      ...frames(2090, 3),
      key('i', 3000),
      ...frames(3010, 4),
      key('Escape', 3080),
      ...frames(3090, 2),
    ],
    { options: { navigationAnimation: 1 } },
  ),
  script(
    'reduced motion: eased views jump and smoothing is off',
    [key('3', 1000), ...frames(1010, 2), ...drag(0, [200, 150], [240, 170], 2000, { count: 3 })],
    { reducedMotion: true, options: { navigationAnimation: 1, motionSmoothing: 'full' } },
  ),
  script('spin, by key and by the option', [
    key(' ', 1000),
    ...frames(1010, 6),
    key(' ', 1200),
    ...frames(1210, 2),
    { spin: true },
    ...frames(1300, 5),
    // A drag during the spin.
    ...drag(0, [200, 150], [220, 150], 1400, { count: 2 }),
    ...frames(1500, 3),
    { spin: true },
    ...frames(1600, 2),
    { stop: true },
    ...frames(1700, 2),
  ]),
  script('spin with Y up', [{ spin: true }, ...frames(1000, 6)], {
    view: 'front',
    options: { upAxis: 'y' },
  }),
  script(
    'keys with Y up',
    [
      key('ArrowLeft', 1000),
      key('ArrowUp', 1010),
      ...Array.from({ length: 20 }, (_, i) => key('ArrowDown', 1020 + i, false, true)),
      key('ArrowUp', 1100, true),
      ...['1', '2', '3', '4', '5', '6', 'i'].map((k, i) => key(k, 1200 + 10 * i)),
      key('0', 1300),
      ...drag(0, [200, 150], [260, 190], 1400, { count: 3 }),
    ],
    { view: 'front-top-left', options: { upAxis: 'y' } },
  ),
  script(
    'light smoothing: orbit, roll and pan',
    [
      ...drag(0, [200, 150], [280, 200], 1000, { smoothed: true }),
      ...drag(1, [200, 150], [260, 150], 2000, { smoothed: true }),
      ...drag(2, [200, 150], [150, 120], 3000, { smoothed: true }),
    ],
    { options: { motionSmoothing: 'light' } },
  ),
  script(
    'full smoothing: orbit, then input before the run-on ends',
    [
      ...drag(0, [200, 150], [300, 220], 1000, { count: 4 }),
      ...frames(1100, 3),
      // Moves after the release do not cut the run-on short.
      pointer('pointermove', 50, 50, 1150),
      ...frames(1160, 2),
      key('ArrowLeft', 1200),
      ...drag(0, [200, 150], [160, 150], 1300, { count: 3, smoothed: true }),
      pointer('pointerdown', 200, 150, 2000),
      pointer('pointermove', 260, 150, 2016),
      { step: 2020 },
      // A second press while the first drag eases.
      pointer('pointerdown', 260, 150, 2030, 2),
      { step: 2040 },
      pointer('pointerup', 260, 150, 2050, 2),
      ...frames(2060, 3),
    ],
    { options: { motionSmoothing: 'full' } },
  ),
  script(
    'full smoothing: wheel',
    [
      wheel(300, 80, -100, 1000),
      wheel(310, 90, -100, 1005),
      ...frames(1010, 30),
      wheel(100, 200, 200, 2000),
      { step: 2016 },
      key('ArrowUp', 2020),
      ...frames(2030, 2),
      wheel(100, 200, 120, 3000),
      { step: 3016 },
      ...drag(2, [200, 150], [220, 160], 3020, { count: 2 }),
      ...frames(3100, 2),
    ],
    { options: { motionSmoothing: 'full' } },
  ),
  script(
    'full smoothing: a long gap between frames counts as 50 ms',
    [...drag(0, [200, 150], [300, 150], 1000, { count: 2 }), { step: 1500 }, ...frames(1600, 4)],
    { options: { motionSmoothing: 'full' } },
  ),
  script(
    'pan limit',
    [
      ...drag(2, [200, 150], [-400, 150], 1000, { count: 4 }),
      ...drag(2, [200, 150], [200, 900], 2000, { count: 4 }),
      ...Array.from({ length: 10 }, (_, i) => key('ArrowLeft', 3000 + i, true, i > 0)),
      ...drag(0, [200, 150], [240, 150], 4000, { count: 2 }),
    ],
    { options: { panLimit: 1.5 } },
  ),
  script('no pan limit', [...drag(2, [200, 150], [-400, 150], 1000, { count: 4 })], {
    options: { panLimit: 0 },
  }),
  script('orbit sensitivity', [...drag(0, [200, 150], [230, 170], 1000, { count: 3 })], {
    options: { orbitSensitivity: 2.5 },
  }),
  script(
    'a tall viewport',
    [
      key('0', 1000),
      ...drag(2, [150, 200], [100, 260], 1100, { count: 2 }),
      wheel(20, 30, -80, 1200),
    ],
    { viewport: { width: 300, height: 400 }, view: 'right' },
  ),
  script(
    'nothing shown',
    [
      ...drag(0, [200, 150], [240, 170], 1000, { count: 3 }),
      ...drag(2, [200, 150], [240, 170], 2000, { count: 3 }),
      wheel(100, 100, -100, 3000),
      key('0', 3100),
      { limits: true },
    ],
    { box: null },
  ),
  script('touch: one finger and a pair', touchGesture(false)),
  script('touch: a pair under light smoothing', touchGesture(true), {
    options: { motionSmoothing: 'light' },
  }),
  script('touch: a pair under full smoothing', touchGesture(true), {
    options: { motionSmoothing: 'full', orbitPivot: 'modelCenter', modelClickPivot: true },
  }),
  script(
    'touch: a cancel, and a stop while a finger is down',
    [
      finger('pointerdown', 1, 200, 150, 1000),
      finger('pointerdown', 2, 260, 150, 1010),
      finger('pointermove', 2, 270, 160, 1020),
      finger('pointercancel', 1, 200, 150, 1030),
      finger('pointermove', 2, 290, 160, 1040),
      finger('pointerup', 2, 290, 160, 1050),
      finger('pointerdown', 4, 200, 150, 2000),
      finger('pointermove', 4, 230, 150, 2016),
      { stop: true },
      finger('pointermove', 4, 260, 150, 2032),
      finger('pointerup', 4, 260, 150, 2048),
      finger('pointerdown', 5, 100, 100, 3000),
      finger('pointermove', 5, 140, 100, 3016),
      finger('pointerup', 5, 140, 100, 3032),
    ],
    { options: { motionSmoothing: 'light' } },
  ),
];

const at = (state: CameraState, change: Partial<CameraState>): CameraState => ({
  ...state,
  ...change,
});

/** The scripts for `HomeSteps` and `CameraMoves`, which start from the named view's fit. */
function movesScripts(): MovesScript[] {
  const front = namedView('front', 'z');
  const turned: CameraState = {
    direction: [0.6, 0.64, -0.48],
    up: [0, 0.6, 0.8],
    target: [30, -4, 12],
    height: 15,
  };
  return [
    {
      name: 'home steps at once',
      viewport: VIEWPORT,
      upAxis: 'z',
      box: BOX,
      view: 'front',
      actions: [
        { homeStep: true },
        { home: 1000, duration: 0 },
        { set: turned },
        { homeStep: true },
        { home: 1100, duration: 0 },
        { homeStep: true },
        { home: 1200, duration: 0 },
        { homeStep: true },
        { home: 1300, duration: 0 },
        { home: 1400, duration: 0 },
        // A move by the user starts the steps again.
        { set: { ...turned, target: [5, 0, 10], height: 31 } },
        { home: 1500, duration: 0 },
        { set: { ...turned, direction: [0, 1, 0], up: [0, 0, 1] } },
        { homeStep: true },
        { home: 1600, duration: 0 },
        { home: 1700, duration: 0 },
      ],
    },
    {
      name: 'home steps as moves',
      viewport: VIEWPORT,
      upAxis: 'z',
      box: BOX,
      view: 'iso',
      actions: [
        { set: turned },
        { home: 1000, duration: 550 },
        { homeStep: true },
        { frame: 1100 },
        { frame: 1300 },
        { homeStep: true },
        // The next step while a move runs finishes it first.
        { home: 1350, duration: 550 },
        { frame: 1400 },
        { frame: 1950 },
        { frame: 1966 },
        { home: 2000, duration: 300 },
        { frame: 2100 },
        { homeStep: true },
        { frame: 2400 },
        { homeStep: true },
        { home: 2500, duration: 300 },
      ],
    },
    {
      name: 'camera moves',
      viewport: { width: 300, height: 400 },
      upAxis: 'y',
      box: BOX,
      view: 'top',
      actions: [
        { to: at(turned, {}), duration: 300, now: 1000 },
        { frame: 1000 },
        { frame: 1075 },
        { frame: 1150 },
        { frame: 1225 },
        { frame: 1300 },
        { frame: 1316 },
        {
          to: { direction: front.direction, up: front.up, target: [0, 0, 0], height: 80 },
          duration: 250,
          now: 2000,
        },
        { frame: 2100 },
        // A change by the user ends the move where it is.
        { set: at(turned, { height: 40 }) },
        { frame: 2200 },
        { finish: true },
        { to: at(turned, { target: [1, 2, 3] }), duration: 550, now: 3000 },
        { frame: 3100 },
        // A new move first finishes the running one.
        { to: at(turned, { height: 5 }), duration: 550, now: 3200 },
        { frame: 3300 },
        { finish: true },
        { frame: 3400 },
        { to: at(turned, { height: 7 }), duration: 0, now: 4000 },
        { frame: 4100 },
        // A turn half way round.
        {
          to: at(turned, { direction: [-0.6, -0.64, 0.48], up: [0, 0.6, 0.8] }),
          duration: 200,
          now: 5000,
        },
        { frame: 5100 },
        { frame: 5200 },
      ],
    },
  ];
}

function runControls(s: ControlsScript): ControlsCase {
  let box = s.box;
  const camera = new Camera(s.lens);
  camera.attach({
    bounds: () => box,
    aspect: () => s.viewport.width / Math.max(1, s.viewport.height),
    upAxis: () => s.options.upAxis,
    changed: () => {},
  });
  camera.setView(s.view);
  const start = cameraState(camera);
  camera.setState(start);
  const pivots: Array<V3 | null> = [];
  const controls = new Controls(camera, {
    viewport: () => ({ ...s.viewport }),
    options: () => s.options,
    reducedMotion: () => s.reducedMotion,
    pixelRatio: () => s.pixelRatio,
    bounds: () => box,
    centreHit: () => {
      const state = cameraState(camera);
      if (state.projection === 'perspective') {
        const ray = pixelRay(state, s.viewport, s.viewport.width / 2, s.viewport.height / 2);
        return box && forwardHit(box, ray.origin, ray.direction);
      }
      return box && lineHit(box, state.target, state.direction);
    },
    cursorHit: (x, y) => {
      const state = cameraState(camera);
      if (state.projection === 'perspective') {
        const ray = pixelRay(state, s.viewport, x, y);
        return box && forwardHit(box, ray.origin, ray.direction);
      }
      return box && lineHit(box, cursorPoint(state, s.viewport, x, y), state.direction);
    },
    pivot: (point) => pivots.push(point && [...point]),
  });
  const records = s.actions.map((action): ControlsRecord => {
    pivots.length = 0;
    let result: ControlsRecord['result'];
    if ('event' in action) {
      controls.handle(action.event, action.now);
    } else if ('step' in action) {
      result = controls.step(action.step);
    } else if ('stop' in action) {
      controls.stop();
    } else if ('spin' in action) {
      controls.spin = action.spin;
    } else if ('box' in action) {
      box = action.box;
    } else {
      result = controls.limits();
    }
    return {
      camera: cameraState(camera),
      running: controls.running,
      spin: controls.spin,
      pivots: [...pivots],
      ...(result === undefined ? {} : { result }),
    };
  });
  const { view: _, lens: _lens, ...rest } = s;
  return { ...rest, camera: start, records };
}

function runMoves(s: MovesScript): MovesCase {
  const camera = new Camera(s.lens);
  camera.attach({
    bounds: () => s.box,
    aspect: () => s.viewport.width / Math.max(1, s.viewport.height),
    upAxis: () => s.upAxis,
    changed: () => {},
  });
  camera.setView(s.view);
  const start = cameraState(camera);
  camera.setState(start);
  const home = namedView('iso', s.upAxis);
  let clock = 0;
  const steps: Array<(now: number) => boolean> = [];
  const moves = new CameraMoves(camera, (step) => steps.push(step));
  const homeSteps = new HomeSteps();
  const realNow = Object.getOwnPropertyDescriptor(performance, 'now');
  Object.defineProperty(performance, 'now', { value: () => clock, configurable: true });
  try {
    const records = s.actions.map((action): MovesRecord => {
      let result: MovesRecord['result'];
      if ('to' in action) {
        clock = action.now;
        moves.to(action.to, action.duration);
      } else if ('frame' in action) {
        const results = steps.map((step) => step(action.frame));
        const running = steps.filter((_, i) => results[i]);
        steps.length = 0;
        steps.push(...running);
        result = results.some(Boolean);
      } else if ('set' in action) {
        camera.setState(action.set);
      } else if ('finish' in action) {
        moves.finish();
      } else if ('home' in action) {
        clock = action.home;
        moves.finish();
        result = homeSteps.take(camera, home, (view) => moves.to(view, action.duration));
      } else {
        result = homeSteps.next(camera, home, moves.end ?? undefined);
      }
      return {
        camera: cameraState(camera),
        end: moves.end,
        ...(result === undefined ? {} : { result }),
      };
    });
    const { view: _, lens: _lens, ...rest } = s;
    return { ...rest, camera: start, home, records };
  } finally {
    if (realNow) {
      Object.defineProperty(performance, 'now', realNow);
    } else {
      delete (performance as { now?: unknown }).now;
    }
  }
}

function forwardHit(box: Box, origin: V3, direction: V3): V3 | null {
  const hit = lineHit(box, origin, direction);
  return hit && hit.reduce((sum, v, i) => sum + (v - origin[i]) * direction[i], 0) >= 0
    ? hit
    : null;
}

/** Every case, as `controls-cases.json` holds them. */
export function controlsCases(): { controls: ControlsCase[]; moves: MovesCase[] } {
  return { controls: CONTROLS_SCRIPTS.map(runControls), moves: movesScripts().map(runMoves) };
}

export function perspectiveControlsCases(): { controls: ControlsCase[]; moves: MovesCase[] } {
  const lens: CameraValues = {
    projection: 'perspective',
    fov: 50,
    filmGauge: 35,
    filmOffset: 1,
    viewOffset: { fullWidth: 800, fullHeight: 600, x: 100, y: 80, width: 600, height: 450 },
  };
  const perspective: ControlsScript[] = [
    script(
      'perspective: sticky auto pivot with crop',
      [
        ...drag(0, [200, 150], [240, 160], 1000, { count: 1 }),
        ...drag(0, [200, 150], [230, 150], 1100, { count: 1 }),
      ],
      { lens, options: { orbitPivot: 'auto' } },
    ),
    script(
      'perspective: clipped auto pivot and click',
      [wheel(200, 150, -16000, 1000), ...drag(0, [200, 150], [230, 150], 1100, { count: 1 })],
      { lens, options: { orbitPivot: 'auto', modelClickPivot: true } },
    ),
    script(
      'perspective: clipped auto pivot stays at the hit',
      [
        wheel(200, 150, -16000, 1000),
        ...drag(0, [200, 150], [230, 150], 1100, { count: 1 }),
        ...drag(0, [200, 150], [250, 170], 1200, { count: 1 }),
      ],
      { lens, options: { orbitPivot: 'auto' } },
    ),
    script(
      'perspective: roll about the target',
      [...drag(1, [200, 150], [230, 160], 1000, { count: 1 })],
      { lens },
    ),
    script(
      'perspective: pan at picked depth and pan limit',
      [...drag(2, [200, 150], [-400, 150], 1000, { count: 1 })],
      { lens, options: { panLimit: 1.5 } },
    ),
    script(
      'perspective: cursor dolly and zoom limits',
      [{ limits: true }, wheel(300, 80, -100, 1000), wheel(300, 80, 8000, 1100)],
      { lens, options: { maxHeight: 500, zoomOutLimit: 0.05 } },
    ),
    script(
      'perspective: dolly without cursor hit',
      [wheel(300, 80, -100, 1000), wheel(10, 20, 300, 1100)],
      { lens, options: { zoomToCursor: false } },
    ),
    script(
      'perspective: surface standoff',
      [wheel(200, 150, -2000, 1000), wheel(200, 150, -2000, 1100)],
      { view: 'front', lens: { projection: 'perspective', fov: 50, filmGauge: 35 } },
    ),
    script(
      'perspective: picked dolly respects minimum eye distance',
      [wheel(200, 150, -1800, 1000)],
      {
        view: 'front',
        box: { min: [-1, -1, -1], max: [1, 1, 1] },
        lens: { projection: 'perspective', fov: 50, filmGauge: 35 },
        options: { minHeight: 4 },
      },
    ),
    script(
      'perspective: infinity dolly without hit',
      [wheel(200, 150, -2000, 1000), wheel(200, 150, -1000, 1100), wheel(200, 150, 2000, 1200)],
      { box: null, lens },
    ),
    script(
      'perspective: keys and named view easing',
      [
        key('ArrowLeft', 1000),
        key('ArrowUp', 1010, true),
        key('+', 1020),
        key('3', 1100),
        { step: 1150 },
        { step: 1300 },
      ],
      { lens, options: { navigationAnimation: 1 } },
    ),
    script(
      'perspective: smoothed wheel',
      [wheel(300, 80, -100, 1000), { step: 1016 }, { step: 1032 }],
      { lens, options: { motionSmoothing: 'full' } },
    ),
    script(
      'perspective: two fingers pan across a picked face',
      [
        finger('pointerdown', 1, 180, 150, 1000),
        finger('pointerdown', 2, 220, 150, 1010),
        finger('pointermove', 1, 200, 150, 1020),
        finger('pointermove', 2, 240, 150, 1030),
      ],
      {
        view: 'front',
        lens: { projection: 'perspective', fov: 50, filmGauge: 35 },
        options: { motionSmoothing: 'none' },
      },
    ),
    script(
      'perspective: pinch, twist and pan',
      [
        finger('pointerdown', 7, 180, 140, 1000),
        finger('pointerdown', 3, 260, 120, 1010),
        finger('pointermove', 7, 200, 150, 1020),
        finger('pointermove', 3, 280, 140, 1030),
        finger('pointerup', 3, 280, 140, 1040),
      ],
      { lens },
    ),
    script('perspective: spin', [{ spin: true }, { step: 1000 }, { step: 1100 }, { stop: true }], {
      lens,
    }),
  ];
  const withLens = (state: CameraState): CameraState => ({
    ...state,
    projection: 'perspective',
    fov: 50,
    filmGauge: 35,
    filmOffset: 1,
    viewOffset: lens.viewOffset,
    distance: state.height / (2 * Math.tan((50 * Math.PI) / 360)),
  });
  const moves = movesScripts().map((s, i) => ({
    ...s,
    actions: s.actions.slice(i === 0 ? 2 : 0, i === 0 ? 10 : 5),
  }));
  const perspectiveMoves = moves.map(
    (s): MovesScript => ({
      ...s,
      name: `perspective: ${s.name}`,
      lens,
      actions: s.actions.map((action) =>
        'to' in action
          ? { ...action, to: withLens(action.to) }
          : 'set' in action
            ? { ...action, set: withLens(action.set) }
            : action,
      ),
    }),
  );
  return {
    controls: perspective.map(runControls),
    moves: perspectiveMoves.map(runMoves),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const out = new URL('./controls-cases.json', import.meta.url);
  writeFileSync(out, `${JSON.stringify(controlsCases(), null, 2)}\n`);
  // One action and its result per line keeps the checked-in TS↔Rust fixture readable.
  const perspective = perspectiveControlsCases();
  const cases = (items: Array<ControlsCase | MovesCase>) =>
    items
      .map((item) => {
        const { actions, records, ...setup } = item;
        return `    ${JSON.stringify(setup).slice(0, -1)},\n      "actions": [\n${actions.map((action) => `        ${JSON.stringify(action)}`).join(',\n')}\n      ],\n      "records": [\n${records.map((record) => `        ${JSON.stringify(record)}`).join(',\n')}\n      ]\n    }`;
      })
      .join(',\n');
  writeFileSync(
    new URL('./perspective-controls-cases.json', import.meta.url),
    `{\n  "controls": [\n${cases(perspective.controls)}\n  ],\n  "moves": [\n${cases(perspective.moves)}\n  ]\n}\n`,
  );
}
