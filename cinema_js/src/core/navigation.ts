// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// How input moves the camera (DESIGN.md §5.6). The camera mathematics follows Cinema's
// `camera_motion` crate (`camera_motion/src/motion.rs`); `navigation-cases.json`
// holds that crate's replies to scripted input, and the unit tests check this file against them.
//
// - Drag actions orbit, roll, pan or zoom. The binding resolver chooses mouse actions.
// - The wheel zooms about the cursor.
// - Keys: arrows turn 5 degrees, Shift + arrows pan a tenth of the view, + and - zoom a step,
//   1 to 6 and I go to named views, Space spins, Escape stops.
// - Two fingers (`touchpair`) pan, pinch to zoom and twist to roll, all at once.
//
// Screen points are CSS pixels from the canvas's top left corner. Perspective input moves the
// eye at fixed field of view; orthographic input keeps the original height-based behaviour.

import type { Action, CameraGesture, DragAction } from './actions.ts';
import type { CameraState } from './camera.ts';
import { pixelRay, projectionExtents, unproject } from './projection.ts';
import { cameraPolicy } from './schemes.ts';
import { interpolateView } from './smoothing.ts';
import { cross, dot, normalize } from './vec3.ts';
import type { Box, Vec3Like, ViewName } from './views.ts';

/** CSS pixels a mouse moves before a press becomes a drag. */
const DRAG_THRESHOLD = 4;
/** The wheel's zoom: each CSS pixel of wheel changes the height by this share of a percent. */
const WHEEL_GAIN = 0.05;
/** How long a key's named view takes, in ms, when `navigationAnimation` is on. */
const NAMED_VIEW_MS = 200;
/** The spin's rate about the up axis, in radians a second. */
const SPIN_RATE = Math.PI / 6;
/** The least spread of two fingers that counts, in CSS pixels. */
const SPREAD_FLOOR = 20;
/** The least change of spread that pinches, in CSS pixels. */
const SPREAD_THRESHOLD = 2;
/** The most one sample may pinch, as a ratio of spreads. */
const PINCH_RATIO_CAP = 1.5;
/** An elevation by keys stops this far short of straight up or down, in radians. */
const POLE_MARGIN = 0.02;

type V3 = [number, number, number];

/** What one call needs to know about the view. */
export type NavigationView = {
  camera: CameraState;
  /** The canvas's size in CSS pixels. */
  width: number;
  height: number;
  upAxis: 'z' | 'y';
  reducedMotion: boolean;
  /** The box of everything shown; the pivot falls back to its centre. */
  bounds: Box | null;
  orbitSensitivity: number;
  zoomToCursor: boolean;
  minHeight: number;
  maxHeight: number;
  /** Named views ease over 200 ms when this is above 0. */
  navigationAnimation: number;
  /** The point an orbit that starts with this press turns about; else the box's centre. */
  pivotHit: Vec3Like | null;
  /** A picked surface under the wheel or pinch midpoint, if any. */
  cursorHit?: Vec3Like | null;
};

/** What a call did: the new camera (`null` when unchanged) and what is running. */
export type NavigationReply = {
  camera: CameraState | null;
  /** Whether a drag, an eased view or a spin runs, so `step` is wanted. */
  moving: boolean;
  /** The point a running orbit turns about. */
  pivot: V3 | null;
  /** Whether a mouse drag or two fingers are panning. */
  panning: boolean;
};

export type CameraAction = Extract<
  Action,
  {
    type:
      | DragAction
      | 'zoom'
      | 'transformTouch'
      | 'turn'
      | 'panStep'
      | 'zoomStep'
      | 'setView'
      | 'toggleSpin'
      | 'stopMotion';
  }
>;

type LegacyAction = 'orbit' | 'pan' | 'roll' | 'zoom' | 'constrained';

function orbitGain(view: NavigationView): number {
  return cameraPolicy().orbitGain * view.orbitSensitivity;
}

/** A press: its action, where it started and was last, and the pivot it turns about. */
type Drag = {
  id: number;
  action: LegacyAction;
  start: [number, number];
  last: [number, number];
  /** False until the pointer has moved `DRAG_THRESHOLD` (at once for two fingers). */
  active: boolean;
  pivot: V3;
};

/** Two fingers: their places, and the spread and angle last used. */
type Pair = {
  drag: Drag;
  spread: number;
  observed: number | null;
  angle: number | null;
};

export class Navigation {
  private drag: Drag | null = null;
  private pair: Pair | null = null;
  /** A named view easing in: from, to, and when it started, in ms. */
  private eased: { from: CameraState; to: CameraState; start: number } | null = null;
  /** When the spin last moved the camera; `NaN` before its first frame. */
  private spinAt: number | null = null;

  /** Whether the spin is on. */
  get spinning(): boolean {
    return this.spinAt !== null;
  }

  set spinning(on: boolean) {
    this.spinAt = on ? Number.NaN : null;
  }

  /** Midpoint whose surface hit the next touch-pair update must preserve. */
  touchPairAnchor(): [number, number] | null {
    const drag = this.pair?.drag;
    return drag ? (drag.active ? drag.last : drag.start) : null;
  }

  /** Stops every motion. */
  stop(): void {
    this.drag = null;
    this.pair = null;
    this.eased = null;
    this.spinAt = null;
  }

  /** End a one-finger orbit before a second contact starts a touch pair. */
  finishDrag(view: NavigationView): NavigationReply {
    const drag = this.drag;
    this.drag = null;
    const camera =
      drag?.active &&
      (drag.action === 'orbit' || drag.action === 'constrained') &&
      view.camera.projection !== 'perspective'
        ? atDepth(view.camera, drag.pivot)
        : null;
    return this.reply(camera);
  }

  preparePress(gesture: CameraGesture, view: NavigationView, _now: number): NavigationReply {
    if (gesture.policy.stopEasingOnPress) this.eased = null;
    const action = gesture.action;
    this.drag = action
      ? {
          id: gesture.id,
          action:
            action === 'orbitConstrained' ? 'constrained' : action === 'zoomDrag' ? 'zoom' : action,
          start: [...gesture.at],
          last: [...gesture.at],
          active: false,
          pivot:
            action === 'pan' && view.camera.projection === 'perspective' && gesture.cursorHit
              ? [...gesture.cursorHit]
              : [...gesture.pivot],
        }
      : null;
    return this.reply(null);
  }

  action(action: CameraAction, view: NavigationView, now: number): NavigationReply {
    let camera: CameraState | null = null;
    switch (action.type) {
      case 'orbit':
      case 'orbitConstrained':
      case 'pan':
      case 'roll':
      case 'zoomDrag': {
        const { step, at, gesture } = action.payload;
        if (step === 'begin') return this.preparePress(gesture, view, now);
        const drag = this.drag;
        if (!drag || drag.id !== gesture.id) break;
        if (step !== 'update') {
          this.drag = null;
          if (
            drag.active &&
            (drag.action === 'orbit' || drag.action === 'constrained') &&
            view.camera.projection !== 'perspective'
          )
            camera = atDepth(view.camera, drag.pivot);
          break;
        }
        if (
          !drag.active &&
          Math.hypot(at[0] - drag.start[0], at[1] - drag.start[1]) < DRAG_THRESHOLD
        )
          break;
        const from = drag.active ? drag.last : drag.start;
        drag.active = true;
        drag.last = [...at];
        camera =
          drag.action === 'zoom'
            ? zoom(view, drag.start, ((at[1] - from[1]) * 48) / 100)
            : moved(view, drag.action, [at[0] - from[0], at[1] - from[1]], drag.pivot);
        break;
      }
      case 'zoom':
        this.eased = null;
        camera = zoom(view, [...action.payload.at], action.payload.delta);
        break;
      case 'transformTouch': {
        const { gesture, contacts, step } = action.payload;
        if (step === 'begin' || !this.pair) {
          const [a, b] = contacts;
          const observed = Math.hypot(b[0] - a[0], b[1] - a[1]);
          this.pair = {
            drag: {
              id: -1,
              action: 'pan',
              start: [...gesture.at],
              last: [...gesture.at],
              active: false,
              pivot: [...gesture.pivot],
            },
            spread: Math.max(observed, SPREAD_FLOOR),
            observed,
            angle: Math.atan2(b[1] - a[1], b[0] - a[0]),
          };
          if (step === 'begin') break;
        }
        camera = this.pinch(
          contacts.map(([x, y]) => ({ x, y })) as [
            { x: number; y: number },
            { x: number; y: number },
          ],
          view,
        );
        if (step === 'end' || step === 'cancel') this.pair = null;
        break;
      }
      case 'turn':
        camera = upright(constrained(view, action.payload.yaw, action.payload.pitch));
        break;
      case 'panStep':
        camera = moved(
          view,
          'pan',
          [action.payload.x * view.height, action.payload.y * view.height],
          view.camera.target,
        );
        break;
      case 'zoomStep':
        camera = zoom(view, [view.width / 2, view.height / 2], action.payload.delta);
        break;
      case 'setView': {
        const to = { ...view.camera, ...namedView(action.payload.view, view.upAxis) };
        if (
          action.payload.transition === 'instant' ||
          view.reducedMotion ||
          view.navigationAnimation <= 0
        ) {
          this.eased = null;
          camera = to;
        } else this.eased = { from: view.camera, to, start: now };
        break;
      }
      case 'toggleSpin':
        this.eased = null;
        this.spinning = !this.spinning;
        break;
      case 'stopMotion':
        this.stop();
        break;
    }
    return this.reply(camera);
  }

  /** Eased views and spin at `now` (ms). */
  step(now: number, view: NavigationView): NavigationReply {
    let camera: CameraState | null = null;
    const eased = this.eased;
    if (eased) {
      const t = Math.min(1, (now - eased.start) / NAMED_VIEW_MS);
      if (view.reducedMotion || t >= 1) {
        camera = eased.to;
        this.eased = null;
      } else {
        // Fast at first, slowing to the end.
        camera = interpolateView(eased.from, eased.to, 1 - (1 - t) ** 3);
      }
    }
    if (this.spinAt !== null) {
      const elapsed = Number.isNaN(this.spinAt) ? 0 : (now - this.spinAt) / 1000;
      const from = camera ?? view.camera;
      const angle = SPIN_RATE * elapsed;
      const up = worldUp(view.upAxis);
      camera = upright({
        ...from,
        direction: rotate(from.direction, up, angle),
        up: rotate(from.up, up, angle),
      });
      this.spinAt = now;
    }
    return this.reply(camera);
  }

  private reply(camera: CameraState | null): NavigationReply {
    const drag = this.pair?.drag ?? this.drag;
    return {
      camera,
      moving: drag?.active === true || this.eased !== null || this.spinAt !== null,
      pivot:
        drag?.active && (drag.action === 'orbit' || drag.action === 'constrained')
          ? drag.pivot
          : null,
      panning: drag?.action === 'pan',
    };
  }

  /** Two fingers moved: the pan of their midpoint, the pinch of their spread, the twist. */
  private pinch(
    contacts: [{ x: number; y: number }, { x: number; y: number }],
    view: NavigationView,
  ): CameraState | null {
    const pair = this.pair;
    if (!pair) {
      return null;
    }
    const [a, b] = contacts;
    const centre = middle([
      [a.x, a.y],
      [b.x, b.y],
    ]);
    const observed = Math.hypot(b.x - a.x, b.y - a.y);
    const angle = Math.atan2(b.y - a.y, b.x - a.x);
    const oldObserved = pair.observed;
    const oldAngle = pair.angle;
    pair.observed = observed;
    pair.angle = angle;
    const twist = oldAngle !== null && oldObserved !== null && oldAngle !== angle;
    const accepted = pair.spread;
    const spread = Math.max(observed, SPREAD_FLOOR);
    const pinch = Math.abs(spread - accepted) >= SPREAD_THRESHOLD;
    const ratio = pinch ? clamp(spread / accepted, 1 / PINCH_RATIO_CAP, PINCH_RATIO_CAP) : 1;
    if (pinch) {
      pair.spread = spread;
    }
    const drag = pair.drag;
    const oldCentre = drag.active ? drag.last : drag.start;
    drag.active = true;
    drag.last = centre;
    const camera = view.camera;
    const from = basis(camera);
    let up = from.up;
    if (twist) {
      const change = Math.atan2(
        Math.sin(angle - (oldAngle as number)),
        Math.cos(angle - (oldAngle as number)),
      );
      up = rotate(from.up, from.direction, -change);
    }
    const to = basis({ ...camera, up });
    if (camera.projection === 'perspective') {
      const anchor =
        view.cursorHit ??
        unproject(camera, view, oldCentre[0], oldCentre[1], camera.distance as number);
      // First dolly on the old ray, then carry the anchor from the old midpoint to the new one.
      const dolly = perspectiveDolly(view, oldCentre, 1 / ratio, anchor);
      const depth = (dolly.distance as number) + dot(sub(anchor, dolly.target), to.direction);
      const offset = sub(
        unproject({ ...dolly, up: to.up }, view, centre[0], centre[1], depth),
        dolly.target,
      );
      return { ...dolly, up: to.up, target: sub(anchor, offset) };
    }
    const height = pinch
      ? clamp(camera.height / ratio, view.minHeight, view.maxHeight)
      : camera.height;
    // The model's point under the old midpoint stays under the new one.
    const anchor = add(camera.target, screenOffset(view, oldCentre, from, camera.height));
    const target = sub(anchor, screenOffset(view, centre, to, height));
    return { direction: to.direction, up: to.up, target, height };
  }
}

/** The direction and up of one of Cinema's 27 named views. */
export function namedView(name: ViewName, upAxis: 'z' | 'y'): { direction: V3; up: V3 } {
  // Where the camera is, from the faces the name lists; it looks back the other way.
  const faces: Record<string, V3> = {
    front: [0, -1, 0],
    back: [0, 1, 0],
    left: [-1, 0, 0],
    right: [1, 0, 0],
    top: [0, 0, 1],
    bottom: [0, 0, -1],
  };
  const parts = name === 'iso' ? ['front', 'top', 'right'] : name.split('-');
  const position = parts.reduce<V3>((sum, part) => add(sum, faces[part]), [0, 0, 0]);
  const direction = normalize(position.map((v) => -v));
  // Up is Z, kept square to the direction; straight down or up, the top of the screen is +Y or -Y.
  let up: V3;
  if (Math.abs(direction[2]) > 1 - 1e-12) {
    up = direction[2] < 0 ? [0, 1, 0] : [0, -1, 0];
  } else {
    up = normalize(sub([0, 0, 1], scale(direction, direction[2])));
  }
  // With Y up, the same view has its axes turned: (x, y, z) to (x, z, -y).
  const turn = (v: V3): V3 => (upAxis === 'y' ? [v[0], v[2], -v[1]] : v);
  return { direction: turn(direction), up: turn(up) };
}

/** One drag sample of `delta` CSS pixels. */
function moved(
  view: NavigationView,
  action: LegacyAction,
  delta: [number, number],
  pivot: Vec3Like,
): CameraState {
  const camera = view.camera;
  const from = basis(camera);
  if (action === 'pan') {
    // The model moves with the pointer: the target goes the other way.
    const eyeDepth =
      camera.projection === 'perspective'
        ? (camera.distance as number) + dot(sub(pivot, camera.target), from.direction)
        : 0;
    const extents = camera.projection === 'perspective' ? projectionExtents(camera, view) : null;
    const perX = extents
      ? ((extents.right - extents.left) * Math.max(eyeDepth, 1e-6)) /
        ((camera.distance as number) * view.width)
      : camera.height / view.height;
    const perY = extents
      ? ((extents.top - extents.bottom) * Math.max(eyeDepth, 1e-6)) /
        ((camera.distance as number) * view.height)
      : camera.height / view.height;
    const shift = add(scale(from.right, -delta[0] * perX), scale(from.up, delta[1] * perY));
    return { ...camera, target: add(camera.target, shift) };
  }
  const gain = orbitGain(view);
  let direction: V3;
  let up: V3;
  if (action === 'constrained') {
    // About the world's up by the sideways drag, then tilted by the upward one, kept upright.
    const turned = constrained(view, -delta[0] * gain, -delta[1] * gain);
    direction = basis(turned).direction;
    up = basis(turned).up;
  } else if (action === 'roll') {
    // Turn about the view direction by the sideways drag.
    direction = from.direction;
    up = rotate(from.up, from.direction, -delta[0] * gain);
  } else {
    // Turn about the screen axis at right angles to the drag, by its length.
    const length = Math.hypot(delta[0], delta[1]);
    if (length === 0) {
      return camera;
    }
    const axis = add(scale(from.up, -delta[0] / length), scale(from.right, -delta[1] / length));
    direction = rotate(from.direction, axis, gain * length);
    up = rotate(from.up, axis, gain * length);
  }
  const to = basis({ ...camera, direction, up });
  // The pivot keeps its place on the screen: the target turns about it with the view.
  const target = add(pivot, mapBasis(sub(camera.target, pivot), from, to));
  return { ...camera, direction: to.direction, up: to.up, target };
}

/**
 * The wheel's zoom: the height times `1 + 0.05 * deltaY / 100`, within `minHeight` and
 * `maxHeight`. With `zoomToCursor` the point under `at` keeps its place; without, the middle does.
 */
function zoom(view: NavigationView, at: [number, number], deltaY: number): CameraState {
  const camera = view.camera;
  if (camera.projection === 'perspective') {
    const factor = 1 + (WHEEL_GAIN * deltaY) / 100;
    return perspectiveDolly(view, at, Math.max(0, factor), view.cursorHit);
  }
  const { minHeight: low, maxHeight: high } = view;
  const factor = 1 + (WHEEL_GAIN * deltaY) / 100;
  let height: number;
  if (factor <= 0) {
    height = low;
  } else {
    const attempted = camera.height * factor;
    if (!Number.isFinite(attempted)) {
      height = high;
    } else if ((camera.height < low && factor <= 1) || (camera.height > high && factor >= 1)) {
      // Outside the range already: it may only come back towards it.
      height = camera.height;
    } else if (
      (camera.height < low && attempted < low) ||
      (camera.height > high && attempted > high)
    ) {
      height = attempted;
    } else {
      height = clamp(attempted, low, high);
    }
  }
  if (height === camera.height || !view.zoomToCursor) {
    return { ...camera, height };
  }
  const from = basis(camera);
  const x = (at[0] - view.width / 2) / view.height;
  const y = (view.height / 2 - at[1]) / view.height;
  const shift = add(
    scale(from.right, x * (camera.height - height)),
    scale(from.up, y * (camera.height - height)),
  );
  return { ...camera, height, target: add(camera.target, shift) };
}

/** A small clearance from a picked surface, in mm (or 0.1% of the model diagonal). */
const SURFACE_STANDOFF = 0.01;
/** The least eye-to-target distance in mm (or one hundred-thousandth of the model diagonal). */
const MIN_EYE_DISTANCE = 0.0001;

/** Fixed-lens dolly. A hit determines the ray and step, not the target-plane height. */
function perspectiveDolly(
  view: NavigationView,
  at: [number, number],
  factor: number,
  hit?: Vec3Like | null,
): CameraState {
  const camera = view.camera;
  const distance = camera.distance as number;
  const direction = normalize(camera.direction);
  const eye = sub(camera.target, scale(direction, distance));
  const ray = hit && view.zoomToCursor ? pixelRay(camera, view, at[0], at[1]).direction : direction;
  const toHit = hit ? dot(sub(hit, eye), ray) : 0;
  const validHit = !!hit && view.zoomToCursor && toHit > 0;
  const reference = validHit ? toHit : distance;
  let travel = (1 - factor) * reference;
  if (validHit && travel > 0) {
    const size = view.bounds ? Math.hypot(...sub(view.bounds.max, view.bounds.min)) : 0;
    travel = Math.min(travel, Math.max(0, toHit - Math.max(SURFACE_STANDOFF, size * 0.001)));
  }
  const axial = dot(ray, direction);
  const lensScale = 2 * Math.tan(((camera.fov as number) * Math.PI) / 360);
  const minDistance = Math.max(
    MIN_EYE_DISTANCE,
    view.bounds ? Math.hypot(...sub(view.bounds.max, view.bounds.min)) * 1e-5 : 0,
    view.minHeight / lensScale,
  );
  const maxDistance = view.maxHeight / lensScale;
  if (travel < 0 && Number.isFinite(maxDistance))
    travel = Math.max(travel, Math.min(0, (distance - maxDistance) / axial));
  if (!Number.isFinite(travel)) travel = travel > 0 ? distance : 0;
  if (validHit && travel > 0)
    travel = Math.min(travel, Math.max(0, (distance - minDistance) / axial));
  const nextDistance = Math.max(minDistance, distance - travel * axial);
  const nextEye = add(eye, scale(ray, travel));
  const target = add(nextEye, scale(direction, nextDistance));
  return {
    ...camera,
    target,
    distance: nextDistance,
    height: nextDistance * lensScale,
  };
}

/** A turn by keys: about the world's up by `yaw`, then up or down by `pitch`, upright after. */
function constrained(view: NavigationView, yaw: number, pitch: number): CameraState {
  const camera = view.camera;
  const from = basis(camera);
  const upward = worldUp(view.upAxis);
  const yawed = rotate(from.direction, upward, yaw);
  const right = basis({ ...camera, direction: yawed, up: rotate(from.up, upward, yaw) }).right;
  const elevation = Math.asin(clamp(dot(yawed, upward), -1, 1));
  const limit = Math.PI / 2 - POLE_MARGIN;
  const turned = clamp(elevation + pitch, -limit, limit) - elevation;
  const direction = rotate(yawed, right, turned);
  return { ...camera, direction, up: basis({ ...camera, direction, up: upward }).up };
}

/** The camera with its direction and up made unit and square to each other. */
function upright(camera: CameraState): CameraState {
  const b = basis(camera);
  return { ...camera, direction: b.direction, up: b.up };
}

/** The camera moved along its direction so the target is at `point`'s depth. */
function atDepth(camera: CameraState, point: V3): CameraState {
  const d = basis(camera).direction;
  return { ...camera, target: add(camera.target, scale(d, dot(sub(point, camera.target), d))) };
}

/** A view's right, up and direction, unit and square to each other. */
function basis(camera: CameraState): { right: V3; up: V3; direction: V3 } {
  const direction = normalize(camera.direction);
  const right = normalize(cross(direction, camera.up));
  return { right, up: cross(right, direction), direction };
}

/** `w` turned by the rotation that takes basis `from` to basis `to`. */
function mapBasis(w: V3, from: ReturnType<typeof basis>, to: ReturnType<typeof basis>): V3 {
  return add(
    add(scale(to.right, dot(w, from.right)), scale(to.up, dot(w, from.up))),
    scale(to.direction, dot(w, from.direction)),
  );
}

/** Where a screen point is from the target, in the world, for a view of `height` mm. */
function screenOffset(
  view: NavigationView,
  at: [number, number],
  b: ReturnType<typeof basis>,
  height: number,
): V3 {
  return add(
    scale(b.right, ((at[0] - view.width / 2) * height) / view.height),
    scale(b.up, ((view.height / 2 - at[1]) * height) / view.height),
  );
}

/** `v` turned by `angle` radians about the unit `axis`. */
function rotate(v: Vec3Like, axis: Vec3Like, angle: number): V3 {
  const c = Math.cos(angle);
  const s = Math.sin(angle);
  return add(add(scale(v, c), scale(cross(axis, v), s)), scale(axis, dot(axis, v) * (1 - c)));
}

function worldUp(axis: 'z' | 'y'): V3 {
  return axis === 'y' ? [0, 1, 0] : [0, 0, 1];
}

function middle(points: Array<[number, number]>): [number, number] {
  return [(points[0][0] + points[1][0]) / 2, (points[0][1] + points[1][1]) / 2];
}

const add = (a: Vec3Like, b: Vec3Like): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a: Vec3Like, b: Vec3Like): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const scale = (a: ArrayLike<number>, k: number): V3 => [a[0] * k, a[1] * k, a[2] * k];
const clamp = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));
