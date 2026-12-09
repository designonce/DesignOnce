// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The mouse, touch and keyboard controls (DESIGN.md §5.6, §8.1): how input moves the camera is in
// `navigation.ts`; this adds what the viewer puts around it: the orbit pivot and its rings, motion
// smoothing, touch, the view limits, and the target's depth reset after each input.

import { sphereInsideViewport } from './box-viewport.ts';
import { type Camera, type CameraState, cameraState } from './camera.ts';
import { Navigation, type NavigationReply, type NavigationView } from './navigation.ts';
import type { SchemeName } from './options.ts';
import { catchUp, type MotionSmoothing, SMOOTHING } from './smoothing.ts';
import { dot, normalize } from './vec3.ts';
import { type HeightLimits, heightLimits, keepInPanArea } from './view-limits.ts';
import { type Box, boxCenter } from './views.ts';

const sameBounds = (a: Box | null, b: Box | null): boolean =>
  a === null || b === null
    ? a === b
    : a.min[0] === b.min[0] &&
      a.min[1] === b.min[1] &&
      a.min[2] === b.min[2] &&
      a.max[0] === b.max[0] &&
      a.max[1] === b.max[1] &&
      a.max[2] === b.max[2];
const keepBounds = (box: Box | null): Box | null =>
  box && {
    min: [box.min[0], box.min[1], box.min[2]],
    max: [box.max[0], box.max[1], box.max[2]],
  };

/** A pointer's input: its `PointerEvent` id and type, and its place and buttons. */
export type PointerInput = {
  type: 'pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel';
  id: number;
  device: 'mouse' | 'pen' | 'touch';
  x: number;
  y: number;
  button: number;
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
};

/** One finger of a two-finger gesture. */
type Contact = { id: number; x: number; y: number };

/** Pointer, wheel and key input, in CSS pixels from the canvas's top left corner. */
export type InputEvent =
  | PointerInput
  | { type: 'touchpair'; contacts: [Contact, Contact] }
  | { type: 'wheel'; x: number; y: number; deltaY: number; ctrlKey?: boolean }
  | {
      type: 'keydown';
      key: string;
      shiftKey: boolean;
      ctrlKey?: boolean;
      altKey?: boolean;
      metaKey?: boolean;
      repeat: boolean;
    }
  | {
      type: 'keyup';
      key: string;
      shiftKey: boolean;
      ctrlKey?: boolean;
      altKey?: boolean;
      metaKey?: boolean;
      repeat: boolean;
    }
  | { type: 'blur' };

/** What the controls read from the viewer. */
export type ControlsHost = {
  viewport(): { width: number; height: number };
  options(): {
    scheme?: SchemeName;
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
  reducedMotion(): boolean;
  /** Device pixels to one CSS pixel. */
  pixelRatio(): number;
  /** The box of everything shown, for a keyboard fit; `null` when nothing is shown. */
  bounds(): Box | null;
  /** Where a ray from the middle of the view meets the model; `null` when it misses. */
  centreHit(): [number, number, number] | null;
  /** The model's point under a canvas point, in CSS pixels; `null` when there is none. */
  cursorHit(x: number, y: number): [number, number, number] | null;
  /**
   * Where the orbit rings go: the point a running orbit turns about, or during a pan with
   * `viewCenter` or `auto` the point the next orbit would turn about; `null` when neither runs.
   */
  pivot(point: [number, number, number] | null): void;
};

export class Controls {
  private readonly camera: Camera;
  private readonly host: ControlsHost;
  private readonly navigation = new Navigation();
  private moving = false;
  private pivot: string | null = null;
  /**
   * With `viewCenter`, the point orbits turn about until a pan moves it, and the model's box when it
   * was chosen: a change to the model drops it.
   */
  private held: { point: [number, number, number]; bounds: Box | null } | null = null;
  /** The auto choice persists through orbits, but not other camera or bounds changes. */
  private auto: { boxFits: boolean; bounds: Box | null } | null = null;
  private cameraSnapshot: number;
  private panning = false;
  /**
   * An orbit or roll drag under motion smoothing: where the pointer is (`at`), where the navigation
   * has been told it is (`shown`), and whether it has been released. `step` moves `shown` towards
   * `at`, and sends the release once it is there.
   */
  private drag: {
    /** The press, whose id, device, buttons and keys the eased moves keep. */
    pointer: Omit<PointerInput, 'type'>;
    at: [number, number];
    shown: [number, number];
    released: boolean;
    last: number;
  } | null = null;
  /** The fingers down, by pointer id, and their places. */
  private readonly touches = new Map<number, [number, number]>();
  /**
   * A two-finger gesture under motion smoothing: each finger's place from the pair's midpoint as
   * the navigation has been told it, eased towards where it is. The midpoint itself follows exactly.
   */
  private pair: { shown: Map<number, [number, number]>; last: number; moved: boolean } | null =
    null;
  /** Wheel input not yet given to the navigation, under motion smoothing. */
  private wheel: { x: number; y: number; left: number; last: number } | null = null;
  /** The last time given to the navigation, which must not go back. */
  private clock = Number.NEGATIVE_INFINITY;

  constructor(camera: Camera, host: ControlsHost) {
    this.camera = camera;
    this.host = host;
    this.cameraSnapshot = camera.revision;
  }

  /** Whether a spin is on. */
  get spin(): boolean {
    return this.navigation.spinning;
  }

  set spin(on: boolean) {
    this.navigation.spinning = on;
    this.moving ||= on;
  }

  /** True while an eased move, a spin or smoothed input runs. */
  get running(): boolean {
    return this.moving || this.drag !== null || this.wheel !== null || this.pair?.moved === true;
  }

  /** The smoothing in force: the option's, or none where the user asks for reduced motion. */
  private smoothing() {
    return SMOOTHING[this.host.reducedMotion() ? 'none' : this.host.options().motionSmoothing];
  }

  handle(event: InputEvent, now: number): void {
    if (event.type === 'keyup' || event.type === 'blur') return;
    if ('device' in event && event.device === 'touch') {
      this.touch(event, now);
      return;
    }
    // CATIA and Creo zoom with Ctrl and the wheel only, as Cinema's mouse mode does.
    const { scheme } = this.host.options();
    if (event.type === 'wheel' && (scheme === 'catia' || scheme === 'creo') && !event.ctrlKey) {
      return;
    }
    const { timeConstant } = this.smoothing();
    if (event.type === 'pointermove' && this.drag) {
      // After the release, moves of the free pointer would only cut the drag's run-on short.
      if (!this.drag.released) {
        this.drag.at = [event.x, event.y];
      }
      return;
    }
    if (event.type === 'pointerup' && this.drag && !this.drag.released) {
      this.drag.at = [event.x, event.y];
      this.drag.released = true;
      return;
    }
    if (event.type === 'wheel' && timeConstant > 0) {
      this.wheel ??= { x: event.x, y: event.y, left: 0, last: now };
      this.wheel.x = event.x;
      this.wheel.y = event.y;
      this.wheel.left += event.deltaY;
      return;
    }
    // Anything else first finishes the smoothed input, so the navigation sees events in order.
    this.flush(now);
    this.forward(event, now);
    // A pan follows the pointer exactly; an orbit or roll eases after it.
    if (event.type === 'pointerdown' && timeConstant > 0 && event.button !== 2) {
      const { type: _, ...pointer } = event;
      this.drag = {
        pointer,
        at: [event.x, event.y],
        shown: [event.x, event.y],
        released: false,
        last: now,
      };
    }
  }

  /**
   * A finger's input. One finger is a mouse drag with the finger's id, so it starts, turns, eases
   * and runs on as the mouse does; Cinema's own touch orbit turns the other way vertically in the
   * default scheme. In the `select` scheme, whose left button selects, the finger presses the
   * right button, which orbits there. Two fingers are Cinema's touch contacts, and their moves go as one `touchpair`,
   * from which Cinema pans, pinches to zoom and twists to roll in one gesture; under motion
   * smoothing the pinch and twist ease while the pan follows exactly. A third finger is left out.
   */
  private touch(event: PointerInput, now: number): void {
    const fingers = this.touches;
    const button = this.host.options().scheme === 'select' ? 2 : 0;
    const as = (type: PointerInput['type'], id: number, device: PointerInput['device']) => {
      const [x, y] = fingers.get(id) ?? [event.x, event.y];
      return { ...event, type, id, device, x, y, button: device === 'mouse' ? button : 0 };
    };
    const contacts = [...fingers.keys()].slice(0, 2);
    if (event.type === 'pointerdown') {
      if (fingers.size >= 2) {
        return;
      }
      fingers.set(event.id, [event.x, event.y]);
      if (fingers.size === 1) {
        this.handle(as('pointerdown', event.id, 'mouse'), now);
        return;
      }
      // The second finger: the first's drag ends where the finger is, and both become contacts.
      const [first, second] = [...fingers.keys()];
      this.endDrag(now);
      this.forward(as('pointerdown', first, 'touch'), now);
      this.forward(as('pointerdown', second, 'touch'), now);
      this.pair = { shown: this.pairOffsets(), last: now, moved: false };
      return;
    }
    if (!contacts.includes(event.id)) {
      if (event.type !== 'pointermove') {
        fingers.delete(event.id);
      }
      return;
    }
    fingers.set(event.id, [event.x, event.y]);
    if (contacts.length === 1) {
      this.handle(as(event.type, event.id, 'mouse'), now);
      if (event.type !== 'pointermove') {
        fingers.delete(event.id);
      }
      return;
    }
    if (event.type === 'pointermove') {
      if (this.pair && this.smoothing().timeConstant > 0) {
        this.pair.moved = true;
      } else {
        this.sendPair(this.pairOffsets(), now);
      }
      return;
    }
    // One of two lifts: the gesture ends where the fingers are, and the other finger goes on as a
    // one-finger drag.
    this.sendPair(this.pairOffsets(), now);
    this.pair = null;
    const other = contacts.find((id) => id !== event.id) as number;
    this.forward(as(event.type, event.id, 'touch'), now);
    this.forward(as('pointerup', other, 'touch'), now);
    fingers.delete(event.id);
    this.handle(as('pointerdown', other, 'mouse'), now);
  }

  /** The first two fingers' places from their midpoint, by id. */
  private pairOffsets(): Map<number, [number, number]> {
    const ids = [...this.touches.keys()].slice(0, 2);
    const [mx, my] = this.pairMiddle();
    return new Map(
      ids.map((id) => {
        const [x, y] = this.touches.get(id) as [number, number];
        return [id, [x - mx, y - my]];
      }),
    );
  }

  private pairMiddle(): [number, number] {
    const points = [...this.touches.values()].slice(0, 2);
    return [(points[0][0] + points[1][0]) / 2, (points[0][1] + points[1][1]) / 2];
  }

  /** Sends the pair at its midpoint plus `offsets`. */
  private sendPair(offsets: Map<number, [number, number]>, now: number): void {
    const [mx, my] = this.pairMiddle();
    const [a, b] = [...offsets]
      .sort(([i], [j]) => i - j)
      .map(([id, [dx, dy]]) => ({ id, x: mx + dx, y: my + dy }));
    this.forward({ type: 'touchpair', contacts: [a, b] }, now);
  }

  /** Ends a one-finger or mouse drag where the pointer is, smoothed or not. */
  private endDrag(now: number): void {
    const drag = this.drag;
    this.flush(now);
    if (drag && !drag.released) {
      this.forward({ ...drag.pointer, type: 'pointerup', x: drag.at[0], y: drag.at[1] }, now);
    }
  }

  /** Gives the navigation what smoothed input is left, at once. */
  private flush(now: number): void {
    const drag = this.drag;
    if (drag) {
      this.drag = null;
      const pointer = { ...drag.pointer, x: drag.at[0], y: drag.at[1] };
      this.forward({ type: 'pointermove', ...pointer }, now);
      if (drag.released) {
        this.forward({ type: 'pointerup', ...pointer }, now);
      }
    }
    const wheel = this.wheel;
    if (wheel) {
      this.wheel = null;
      this.forward({ type: 'wheel', x: wheel.x, y: wheel.y, deltaY: wheel.left }, now);
    }
  }

  /** Moves smoothed input a frame on: a share of what is left, by the time since the last frame. */
  private ease(now: number): void {
    const { timeConstant } = this.smoothing();
    const pair = this.pair;
    if (pair?.moved) {
      const share = catchUp(now - pair.last, timeConstant);
      const target = this.pairOffsets();
      let close = true;
      for (const [id, [x, y]] of target) {
        const [sx, sy] = pair.shown.get(id) ?? [x, y];
        const next: [number, number] = [sx + (x - sx) * share, sy + (y - sy) * share];
        const near = Math.hypot(next[0] - x, next[1] - y) < 0.25;
        close &&= near;
        pair.shown.set(id, near ? [x, y] : next);
      }
      pair.last = now;
      pair.moved = !close;
      this.sendPair(pair.shown, now);
    } else if (pair) {
      pair.last = now;
    }
    const drag = this.drag;
    if (drag) {
      const share = catchUp(now - drag.last, timeConstant);
      drag.last = now;
      const shown = drag.shown.map((v, i) => v + (drag.at[i] - v) * share) as [number, number];
      const close = Math.hypot(shown[0] - drag.at[0], shown[1] - drag.at[1]) < 0.25;
      drag.shown = close ? [...drag.at] : shown;
      const pointer = { ...drag.pointer, x: drag.shown[0], y: drag.shown[1] };
      this.forward({ type: 'pointermove', ...pointer }, now);
      if (close && drag.released) {
        this.drag = null;
        this.forward({ type: 'pointerup', ...pointer }, now);
      }
    }
    const wheel = this.wheel;
    if (wheel) {
      const share = catchUp(now - wheel.last, timeConstant);
      wheel.last = now;
      const part = Math.abs(wheel.left) < 0.5 ? wheel.left : wheel.left * share;
      wheel.left -= part;
      if (wheel.left === 0) {
        this.wheel = null;
      }
      this.forward({ type: 'wheel', x: wheel.x, y: wheel.y, deltaY: part }, now);
    }
  }

  /** Gives one event to the navigation, with the fit keys and pivots the viewer adds. */
  private forward(event: InputEvent, at: number): void {
    const now = Math.max(at, this.clock);
    this.clock = now;
    this.checkExternalCamera();
    // The fit keys use the camera's own fit, so every fit frames the model the same way.
    if (
      event.type === 'keydown' &&
      !event.repeat &&
      (event.key === '0' || (event.shiftKey && (event.key === 'H' || event.key === 'h')))
    ) {
      this.navigation.stop();
      this.moving = false;
      this.camera.fit();
      this.auto = null;
      this.cameraSnapshot = this.camera.revision;
      return;
    }
    // An orbit takes its pivot when it starts, so only a press needs a hit.
    const hit = event.type === 'pointerdown' ? this.pivotHit(event.x, event.y) : null;
    const pairAnchor = event.type === 'touchpair' ? this.navigation.touchPairAnchor() : null;
    const cursor =
      event.type === 'wheel' || event.type === 'pointerdown'
        ? this.camera.projection === 'perspective'
          ? this.host.cursorHit(event.x, event.y)
          : null
        : pairAnchor
          ? this.host.cursorHit(pairAnchor[0], pairAnchor[1])
          : null;
    this.apply(
      this.navigation.handle(event, this.view(hit, cursor), now),
      event.type === 'pointerup' || event.type === 'pointercancel',
    );
  }

  /** Moves smoothed input, eased views and spin on; true while one runs. */
  step(at: number): boolean {
    this.checkExternalCamera();
    this.ease(at);
    const now = Math.max(at, this.clock);
    this.clock = now;
    this.apply(this.navigation.step(now, this.view()), this.navigation.spinning);
    return this.running;
  }

  /** Stops every motion. */
  stop(): void {
    this.drag = null;
    this.wheel = null;
    this.pair = null;
    this.touches.clear();
    this.navigation.stop();
    this.moving = false;
    this.showPivot(null);
  }

  private apply(reply: NavigationReply, orbitEnd = false): void {
    this.moving = reply.moving;
    if (reply.camera) {
      if (!reply.pivot && !orbitEnd) {
        this.auto = null;
        if (this.host.options().orbitPivot === 'auto') this.held = null;
      }
      this.camera.setState(this.inPanArea(reply.camera));
    }
    if (reply.panning) this.auto = null;
    if (!reply.moving) {
      this.settleDepth();
    }
    if (this.panning && !reply.panning) {
      // A pan has ended: later orbits turn about what is now at the middle of the view.
      this.hold(this.host.centreHit());
    }
    this.panning = reply.panning;
    this.cameraSnapshot = this.camera.revision;
    this.showPivot(reply.pivot ?? (reply.panning ? this.nextPivot() : null));
  }

  /** The camera moved sideways if the model would otherwise leave the pan area (`view-limits.ts`). */
  private inPanArea(state: CameraState): CameraState {
    const box = this.host.bounds();
    if (!box) {
      return state;
    }
    const { width, height } = this.host.viewport();
    return keepInPanArea(
      state,
      box,
      Math.max(width, 1) / Math.max(height, 1),
      this.host.options().panLimit,
    );
  }

  /**
   * Once an input has ended, moves the target along the view to the depth of the model's centre.
   * In orthographic the picture does not change, but the model stays centred in depth, so no run of
   * orbits, pans or zooms moves it towards the camera. Cinema moves the target to the pivot's
   * depth after an orbit; this goes further and does it after every input.
   */
  private settleDepth(): void {
    const box = this.host.bounds();
    if (!box) {
      return;
    }
    const state = cameraState(this.camera);
    const d = normalize(state.direction);
    const centre = boxCenter(box);
    const depth = dot(
      centre.map((v, i) => v - state.target[i]),
      d,
    );
    if (Math.abs(depth) <= 1e-9 * Math.max(1, state.height)) {
      return;
    }
    if (state.projection === 'perspective') {
      // Keep the eye and lens fixed: recentering the target alone changes every pixel.
      const distance = (state.distance as number) + depth;
      if (distance <= 0) return;
      const target = state.target.map((v, i) => v + d[i] * depth) as [number, number, number];
      this.camera.setState({
        ...state,
        target,
        distance,
        height: 2 * distance * Math.tan(((state.fov as number) * Math.PI) / 360),
      });
      return;
    }
    const target = state.target.map((v, i) => v + d[i] * depth) as [number, number, number];
    this.camera.setState({ ...state, target });
  }

  /** During a pan, the point an orbit would turn about if it started now. */
  private checkExternalCamera(): void {
    const current = this.camera.revision;
    if (this.cameraSnapshot !== current) {
      this.auto = null;
      if (this.host.options().orbitPivot === 'auto') this.held = null;
      this.cameraSnapshot = current;
    }
  }

  private autoFits(box: Box | null): boolean {
    this.checkExternalCamera();
    if (this.auto && !sameBounds(this.auto.bounds, box)) {
      if (this.host.options().orbitPivot === 'auto') this.held = null;
      this.auto = null;
    }
    this.auto ??= {
      bounds: keepBounds(box),
      boxFits: !!box && sphereInsideViewport(box, cameraState(this.camera), this.host.viewport()),
    };
    return this.auto.boxFits;
  }

  private nextPivot(): [number, number, number] | null {
    const mode = this.host.options().orbitPivot;
    if (mode === 'modelCenter') return null;
    const box = this.host.bounds();
    if (mode === 'auto' && !box) {
      this.autoFits(null);
      const [x, y, z] = cameraState(this.camera).target;
      return [x, y, z];
    }
    if (mode === 'auto' && box && this.autoFits(box)) {
      return boxCenter(box);
    }
    return this.host.centreHit() ?? (box && boxCenter(box));
  }

  private showPivot(point: [number, number, number] | null): void {
    const key = point?.join() ?? null;
    if (key !== this.pivot) {
      this.pivot = key;
      this.host.pivot(point);
    }
  }

  /** The point an orbit from a press at (x, y) turns about; `null` for the model's centre. */
  private pivotHit(x: number, y: number): [number, number, number] | null {
    const { orbitPivot, modelClickPivot, scheme } = this.host.options();
    // Onshape turns about the point pressed, as `modelClickPivot` does.
    const clicked = modelClickPivot || scheme === 'onshape' ? this.host.cursorHit(x, y) : null;
    if (orbitPivot === 'auto') {
      if (clicked) return clicked;
      const box = this.host.bounds();
      if (box && this.autoFits(box)) {
        return boxCenter(box);
      }
      if (!box) this.autoFits(null);
    } else if (orbitPivot === 'modelCenter') {
      return clicked;
    }
    // `viewCenter` keeps its point between orbits; only a pan, a click on the model with
    // `modelClickPivot`, or a change to the model chooses another.
    const bounds = this.host.bounds();
    if (clicked) {
      this.hold(clicked);
    } else if (!this.held || !sameBounds(this.held.bounds, bounds)) {
      this.hold(this.host.centreHit());
    }
    return this.held?.point ?? null;
  }

  /** Keeps a point for later orbits, or none (`null`): the next orbit then chooses one. */
  private hold(point: [number, number, number] | null): void {
    this.held = point && { point, bounds: keepBounds(this.host.bounds()) };
  }

  /**
   * The heights zooms keep within: the options' `minHeight` and `maxHeight`, narrowed so the model
   * is never lost in the distance nor drawn nearer than float32 precision allows (`view-limits.ts`).
   */
  limits(): HeightLimits | null {
    const box = this.host.bounds();
    if (!box) {
      return null;
    }
    const options = this.host.options();
    const limits = heightLimits(
      box,
      cameraState(this.camera).target,
      this.host.viewport(),
      this.host.pixelRatio(),
      options.zoomOutLimit,
    );
    const min = Math.max(options.minHeight, limits.min);
    return { ...limits, min, max: Math.max(min, Math.min(options.maxHeight, limits.max)) };
  }

  private view(
    pivotHit: [number, number, number] | null = null,
    cursorHit: [number, number, number] | null = null,
  ): NavigationView {
    const { width, height } = this.host.viewport();
    const options = this.host.options();
    const limits = this.limits();
    return {
      camera: cameraState(this.camera),
      width: Math.max(1, width),
      height: Math.max(1, height),
      upAxis: options.upAxis,
      reducedMotion: this.host.reducedMotion(),
      bounds: this.host.bounds(),
      orbitSensitivity: options.orbitSensitivity,
      scheme: options.scheme,
      zoomToCursor: options.zoomToCursor,
      minHeight: limits?.min ?? options.minHeight,
      maxHeight: limits?.max ?? options.maxHeight,
      navigationAnimation: options.navigationAnimation,
      pivotHit,
      cursorHit,
    };
  }
}
