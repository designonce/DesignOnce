// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The mouse, touch and keyboard controls (DESIGN.md §5.6, §8.1): how input moves the camera is in
// `navigation.ts`; this adds what the viewer puts around it: the orbit pivot and its rings, motion
// smoothing, touch, the view limits, and the target's depth reset after each input.

import type { CameraGesture, CameraPress } from './actions.ts';
import { sphereInsideViewport } from './box-viewport.ts';
import { type Camera, type CameraState, cameraState } from './camera.ts';
import type { CameraAction } from './navigation.ts';

import { Navigation, type NavigationReply, type NavigationView } from './navigation.ts';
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

/** What the controls read from the viewer. */
export type ControlsHost = {
  viewport(): { width: number; height: number };
  options(): {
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
  private clock = Number.NEGATIVE_INFINITY;
  /**
   * An orbit or roll drag under motion smoothing: where the pointer is (`at`), where the navigation
   * has been told it is (`shown`), and whether it has been released. `step` moves `shown` towards
   * `at`, and sends the release once it is there.
   */
  private actionDrag: {
    action: Extract<
      CameraAction,
      { type: 'orbit' | 'orbitConstrained' | 'pan' | 'roll' | 'zoomDrag' }
    > | null;
    shown: [number, number];
    at: [number, number];
    last: number;
    released: boolean;
  } | null = null;
  private actionWheel: {
    action: Extract<CameraAction, { type: 'zoom' }>;
    left: number;
    last: number;
  } | null = null;
  private actionPair: {
    action: Extract<CameraAction, { type: 'transformTouch' }>;
    shown: [[number, number], [number, number]];
    last: number;
    moved: boolean;
  } | null = null;
  private cancelledDrag = false;
  private cancelledPair = false;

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
    return (
      this.moving ||
      this.actionDrag !== null ||
      this.actionWheel !== null ||
      this.actionPair?.moved === true
    );
  }

  /** The smoothing in force: the option's, or none where the user asks for reduced motion. */
  private smoothing() {
    return SMOOTHING[this.host.reducedMotion() ? 'none' : this.host.options().motionSmoothing];
  }

  preparePress(press: CameraPress): CameraGesture {
    this.checkExternalCamera();
    this.cancelledDrag = false;
    this.cancelledPair = false;
    const previous = press.id === -1 ? this.actionDrag?.action : null;
    this.flushActions(press.pressedAt);
    if (previous)
      this.apply(
        this.navigation.action(
          {
            ...previous,
            payload: {
              ...previous.payload,
              step: 'end',
              at: previous.payload.at,
            },
          } as CameraAction,
          this.view(),
          press.pressedAt,
        ),
        true,
      );
    // Main's touch path releases the first finger's drag before starting the pair.
    // In an orthographic orbit this settles the target at the held pivot's depth.
    if (press.id === -1) this.apply(this.navigation.finishDrag(this.view()), true);
    const [x, y] = press.at;
    const pivot =
      this.pivotHit(x, y) ??
      boxCenter(
        this.host.bounds() ?? {
          min: cameraState(this.camera).target,
          max: cameraState(this.camera).target,
        },
      );
    const cursorHit = this.camera.projection === 'perspective' ? this.host.cursorHit(x, y) : null;
    const gesture: CameraGesture = { ...press, pivot, cursorHit };
    const reply = this.navigation.preparePress(gesture, this.view(), press.pressedAt);
    // A pair starts in this same input; do not show an idle pivot between its contacts.
    if (press.id !== -1) this.apply(reply);
    return gesture;
  }

  action(action: CameraAction, now: number): void {
    this.checkExternalCamera();
    if (
      this.cancelledDrag &&
      (action.type === 'orbit' ||
        action.type === 'orbitConstrained' ||
        action.type === 'pan' ||
        action.type === 'roll' ||
        action.type === 'zoomDrag')
    )
      return;
    if (this.cancelledPair && action.type === 'transformTouch') return;
    if (
      action.type === 'orbit' ||
      action.type === 'orbitConstrained' ||
      action.type === 'pan' ||
      action.type === 'roll' ||
      action.type === 'zoomDrag'
    ) {
      const payload = action.payload;
      const timeConstant = this.smoothing().timeConstant;
      if (
        timeConstant > 0 &&
        payload.gesture.policy.smoothing === 'configured' &&
        (action.type === 'orbit' || action.type === 'orbitConstrained' || action.type === 'roll')
      ) {
        if (payload.step === 'begin') {
          this.flushActions(now);
          this.actionDrag = {
            action: null,
            shown: [...payload.start],
            at: [...payload.start],
            last: now,
            released: false,
          };
          this.apply(this.navigation.action(action, this.view(), now));
          return;
        }
        if (payload.step === 'update' || payload.step === 'end') {
          this.actionDrag ??= {
            action,
            shown: [...payload.start],
            at: [...payload.at],
            last: now,
            released: false,
          };
          this.actionDrag.action = action;
          this.actionDrag.at = [...payload.at];
          this.actionDrag.released = payload.step === 'end';
          return;
        }
      }
    } else if (action.type === 'transformTouch') {
      if (action.payload.step === 'begin') {
        this.actionPair = {
          action,
          shown: action.payload.contacts.map((p) => [...p]) as [[number, number], [number, number]],
          last: now,
          moved: false,
        };
        this.apply(this.navigation.action(action, this.view(), now));
      } else if (
        this.actionPair &&
        this.smoothing().timeConstant > 0 &&
        action.payload.step === 'update'
      ) {
        this.actionPair.action = action;
        this.actionPair.moved = true;
        return;
      } else {
        this.actionPair = null;
        this.apply(
          this.navigation.action(
            action,
            this.view(
              null,
              this.camera.projection === 'perspective'
                ? this.host.cursorHit(
                    ...(this.navigation.touchPairAnchor() ?? action.payload.previous),
                  )
                : null,
            ),
            now,
          ),
        );
        return;
      }
    } else if (
      action.type === 'zoom' &&
      this.smoothing().timeConstant > 0 &&
      action.payload.policy.smoothing === 'configured'
    ) {
      this.actionWheel ??= { action, left: 0, last: now };
      this.actionWheel.action = action;
      this.actionWheel.left += action.payload.delta;
      return;
    }
    this.flushActions(now);
    this.apply(
      this.navigation.action(
        action,
        this.view(
          null,
          this.camera.projection === 'perspective' &&
            (action.type === 'zoom' || action.type === 'transformTouch')
            ? this.host.cursorHit(
                ...(action.type === 'zoom'
                  ? action.payload.at
                  : (this.navigation.touchPairAnchor() ?? action.payload.previous)),
              )
            : null,
        ),
        now,
      ),
      action.type === 'orbit' || action.type === 'orbitConstrained',
    );
  }

  /** Finish queued motion before a claimed camera command. Ignored wheels do not call this. */
  flushPending(now: number): void {
    this.checkExternalCamera();
    this.flushActions(now);
  }

  private flushActions(now: number): void {
    const drag = this.actionDrag;
    this.actionDrag = null;
    if (drag?.action) {
      const payload = { ...drag.action.payload, step: 'update' as const, at: drag.at };
      this.apply(
        this.navigation.action({ ...drag.action, payload } as CameraAction, this.view(), now),
      );
      if (drag.released)
        this.apply(
          this.navigation.action(
            { ...drag.action, payload: { ...payload, step: 'end' } } as CameraAction,
            this.view(),
            now,
          ),
          true,
        );
    }
    const wheel = this.actionWheel;
    this.actionWheel = null;
    if (wheel)
      this.action(
        {
          type: 'zoom',
          payload: {
            ...wheel.action.payload,
            delta: wheel.left,
            policy: { ...wheel.action.payload.policy, smoothing: 'immediate' },
          },
        },
        now,
      );
  }

  /** Moves smoothed input, eased views and spin on; true while one runs. */
  step(at: number): boolean {
    this.checkExternalCamera();
    const pair = this.actionPair;
    if (pair?.moved) {
      const target = pair.action.payload.contacts;
      const share = catchUp(at - pair.last, this.smoothing().timeConstant);
      const middle = (points: readonly (readonly [number, number])[]): [number, number] => [
        (points[0][0] + points[1][0]) / 2,
        (points[0][1] + points[1][1]) / 2,
      ];
      const centre = middle(target);
      const before = middle(pair.shown);
      let close = true;
      const next = pair.shown.map((p, i) => {
        const offset: [number, number] = [p[0] - before[0], p[1] - before[1]];
        const goal: [number, number] = [target[i][0] - centre[0], target[i][1] - centre[1]];
        const moved: [number, number] = [
          offset[0] + (goal[0] - offset[0]) * share,
          offset[1] + (goal[1] - offset[1]) * share,
        ];
        const near = Math.hypot(moved[0] - goal[0], moved[1] - goal[1]) < 0.25;
        close &&= near;
        return [
          centre[0] + (near ? goal[0] : moved[0]),
          centre[1] + (near ? goal[1] : moved[1]),
        ] as [number, number];
      }) as [[number, number], [number, number]];
      pair.shown = next;
      pair.last = at;
      pair.moved = !close;
      this.apply(
        this.navigation.action(
          { ...pair.action, payload: { ...pair.action.payload, contacts: next } },
          this.view(
            null,
            this.camera.projection === 'perspective'
              ? this.host.cursorHit(
                  ...(this.navigation.touchPairAnchor() ?? pair.action.payload.previous),
                )
              : null,
          ),
          at,
        ),
      );
    } else if (pair) pair.last = at;
    const drag = this.actionDrag;
    if (drag && !drag.action) drag.last = at;
    if (drag?.action) {
      const share = catchUp(at - drag.last, this.smoothing().timeConstant);
      drag.last = at;
      const shown = drag.shown.map((v, i) => v + (drag.at[i] - v) * share) as [number, number];
      const close = Math.hypot(shown[0] - drag.at[0], shown[1] - drag.at[1]) < 0.25;
      drag.shown = close ? [...drag.at] : shown;
      this.apply(
        this.navigation.action(
          {
            ...drag.action,
            payload: { ...drag.action.payload, step: 'update', at: drag.shown },
          } as CameraAction,
          this.view(),
          at,
        ),
      );
      if (close && drag.released) {
        this.actionDrag = null;
        this.apply(
          this.navigation.action(
            {
              ...drag.action,
              payload: { ...drag.action.payload, step: 'end', at: drag.shown },
            } as CameraAction,
            this.view(),
            at,
          ),
          true,
        );
      }
    }
    const wheel = this.actionWheel;
    if (wheel) {
      const share = catchUp(at - wheel.last, this.smoothing().timeConstant);
      wheel.last = at;
      const part = Math.abs(wheel.left) < 0.5 ? wheel.left : wheel.left * share;
      wheel.left -= part;
      if (wheel.left === 0) this.actionWheel = null;
      this.apply(
        this.navigation.action(
          { ...wheel.action, payload: { ...wheel.action.payload, delta: part } },
          this.view(
            null,
            this.camera.projection === 'perspective'
              ? this.host.cursorHit(...wheel.action.payload.at)
              : null,
          ),
          at,
        ),
      );
    }
    const now = Math.max(at, this.clock);
    this.clock = now;
    this.apply(this.navigation.step(now, this.view()), this.navigation.spinning);
    return this.running;
  }

  /** Stops every motion. */
  stop(): void {
    this.cancelledDrag ||= this.actionDrag !== null;
    this.cancelledPair ||= this.actionPair !== null;
    this.actionDrag = null;
    this.actionWheel = null;
    this.actionPair = null;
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
      // A direct camera write supersedes any queued motion from previous input.
      if (this.actionDrag || this.actionWheel || this.actionPair || this.moving) this.stop();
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
    const { orbitPivot, modelClickPivot } = this.host.options();
    const clicked = modelClickPivot ? this.host.cursorHit(x, y) : null;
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
      zoomToCursor: options.zoomToCursor,
      minHeight: limits?.min ?? options.minHeight,
      maxHeight: limits?.max ?? options.maxHeight,
      navigationAnimation: options.navigationAnimation,
      pivotHit,
      cursorHit,
    };
  }
}
