// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The camera's controls behind one interface: the input, the eased moves of the view cube and
// `home()`, the home steps and the zoom limits. `PageNavigation` runs them in TypeScript from the
// page's input.

import type { CameraGesture, CameraPress } from '../core/actions.ts';
import { type Camera, type CameraState, cameraState } from '../core/camera.ts';
import { CameraMoves } from '../core/camera-moves.ts';
import { Controls } from '../core/controls.ts';
import { type HomeStep, HomeSteps } from '../core/home.ts';
import type { CameraAction } from '../core/navigation.ts';
import { namedView } from '../core/navigation.ts';
import type { ViewerOptions } from '../core/options.ts';
import { pixelRay } from '../core/projection.ts';
import type { CameraCommand } from '../core/resolve-camera.ts';
import { SMOOTHING } from '../core/smoothing.ts';
import type { HeightLimits } from '../core/view-limits.ts';
import type { Box } from '../core/views.ts';
import type { RenderPort } from './port.ts';

/** How a move to a view is timed: a view change, or a roll, which is quicker. */
export type MoveKind = 'view' | 'roll';

export interface Navigation {
  /** Takes the options that change the controls, after each `viewer.set`. */
  setControls(options: ViewerOptions): void;
  /** Moves to a view over the time `motionSmoothing` gives `kind`. */
  moveTo(view: CameraState, kind: MoveKind): void;
  /** Takes the home button's next step; `null` when the view is already home. */
  home(): HomeStep | null;
  /** The step the next `home()` takes. */
  homeStep(): HomeStep;
  heightLimits(): HeightLimits | null;
  preparePress(press: CameraPress): CameraGesture;
  action(action: CameraCommand, now: number): void;
  flushPending(now: number): void;
  /** Stops each running move, inertia and spin at the current camera. */
  stop(): void;
  /** Whether the spin runs now; the reader can stop or start it with the camera controls. */
  readonly spinning: boolean;
  dispose(): void;
}

/** What a `Navigation` uses of the viewer. */
export type NavigationHost = {
  camera: Camera;
  port: RenderPort;
  options(): ViewerOptions;
  bounds(): Box | null;
  /** Sends pending restyles, so a pick sees them. */
  beforePick(): void;
  onSpinChange?(spin: boolean): void;
};

/** The controls in TypeScript, from the page's input. */
export class PageNavigation implements Navigation {
  private readonly host: NavigationHost;
  private readonly controller: Controls;
  private readonly moves: CameraMoves;
  private readonly homeSteps = new HomeSteps();
  private animating = false;
  private disposed = false;
  private lastSpin: boolean;

  constructor(host: NavigationHost) {
    this.host = host;
    const { camera, port } = host;
    this.moves = new CameraMoves(camera, (step) => port.animate(step));
    this.controller = new Controls(camera, {
      viewport: () => port.rect(),
      options: () => host.options(),
      reducedMotion: () => reducedMotion(),
      bounds: () => host.bounds(),
      pixelRatio: () => globalThis.devicePixelRatio ?? 1,
      centreHit: () => this.centreHit(),
      cursorHit: (x, y) => {
        const rect = port.rect();
        host.beforePick();
        const hits = port.pickAt(cameraState(camera), rect.left + x, rect.top + y);
        return hits[0]?.point ?? null;
      },
      pivot: (point) => port.setOrbitRings(host.options().motionGizmo ? point : null),
    });
    this.controller.spin = host.options().spin;
    this.lastSpin = this.controller.spin;
    this.animate();
  }

  setControls(options: ViewerOptions): void {
    if (!options.motionGizmo) {
      this.host.port.setOrbitRings(null);
    }
    if (options.spin !== this.controller.spin) {
      this.controller.spin = options.spin;
      this.animate();
      this.spinChanged();
    }
  }

  moveTo(view: CameraState, kind: MoveKind): void {
    this.controller.stop();
    const timing = SMOOTHING[smoothing(this.host.options())];
    this.moves.to(view, kind === 'roll' ? timing.rollMs : timing.viewMs);
    this.spinChanged();
  }

  home(): HomeStep | null {
    this.moves.finish();
    return this.homeSteps.take(this.host.camera, this.homeView(), (view) =>
      this.moveTo(view, 'view'),
    );
  }

  homeStep(): HomeStep {
    const end = this.moves.end;
    return this.homeSteps.next(this.host.camera, this.homeView(), end ?? undefined);
  }

  heightLimits(): HeightLimits | null {
    return this.controller.limits();
  }

  preparePress(press: CameraPress): CameraGesture {
    this.moves.cancel();
    const gesture = this.controller.preparePress(press);
    this.animate();
    this.spinChanged();
    return gesture;
  }

  action(action: CameraCommand, now: number): void {
    if (this.disposed) return;
    switch (action.type) {
      case 'fit':
        this.stop();
        this.host.camera.fit();
        break;
      case 'home':
        this.home();
        break;
      case 'moveCamera':
        if (action.payload.transition === 'instant')
          this.host.camera.setState(action.payload.camera);
        else this.moveTo(action.payload.camera, 'view');
        break;
      case 'rollView': {
        const state = cameraState(this.host.camera);
        const angle = (action.payload.degrees * Math.PI) / 180;
        const [x, y, z] = state.up;
        const [dx, dy, dz] = state.direction;
        const cross: [number, number, number] = [dy * z - dz * y, dz * x - dx * z, dx * y - dy * x];
        const next: [number, number, number] = [
          x * Math.cos(angle) + cross[0] * Math.sin(angle),
          y * Math.cos(angle) + cross[1] * Math.sin(angle),
          z * Math.cos(angle) + cross[2] * Math.sin(angle),
        ];
        if (action.payload.transition === 'instant')
          this.host.camera.setState({ ...state, up: next });
        else this.moveTo({ ...state, up: next }, 'roll');
        break;
      }
      default:
        this.controller.action(action as CameraAction, now);
    }
    this.animate();
    this.spinChanged();
  }

  flushPending(now: number): void {
    this.controller.flushPending(now);
    this.animate();
    this.spinChanged();
  }

  stop(): void {
    this.moves.cancel();
    this.controller.stop();
    this.spinChanged();
  }

  private spinChanged(): void {
    const spin = this.controller.spin;
    if (spin === this.lastSpin) return;
    this.lastSpin = spin;
    this.host.onSpinChange?.(spin);
  }

  get spinning(): boolean {
    return this.controller.spin;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.moves.cancel();
    this.controller.stop();
    this.spinChanged();
  }

  /** Runs the controls' eased moves, spin and smoothed input, one step a frame, while any runs. */
  private animate(): void {
    if (this.animating || !this.controller.running) {
      return;
    }
    this.animating = true;
    const step = (now: number): boolean => {
      const more = !this.disposed && this.controller.step(now);
      this.animating = more;
      try {
        this.spinChanged();
      } catch (error) {
        // A port may drop a frame callback that throws. Keep the next frame scheduled.
        if (more) this.host.port.animate(step);
        throw error;
      }
      return more;
    };
    this.host.port.animate(step);
  }

  /** The home view: Cinema's isometric view for the up axis. */
  private homeView() {
    return namedView('iso', this.host.options().upAxis);
  }

  /** Where a ray along the view, through the middle of the canvas, first meets a shown face. */
  private centreHit(): [number, number, number] | null {
    const box = this.host.bounds();
    if (!box) {
      return null;
    }
    const state = cameraState(this.host.camera);
    if (state.projection === 'perspective') {
      const rect = this.host.port.rect();
      const ray = pixelRay(state, rect, rect.width / 2, rect.height / 2);
      this.host.beforePick();
      return this.host.port.pickRay(ray.origin, ray.direction)[0]?.point ?? null;
    }
    const { target, direction } = state;
    const length = Math.hypot(...direction) || 1;
    const along = direction.map((v) => v / length) as [number, number, number];
    // Start the ray behind everything shown, so no face is behind its start.
    const middle = box.min.map((v, i) => (v + box.max[i]) / 2);
    const reach =
      Math.hypot(...box.max.map((v, i) => v - box.min[i])) +
      Math.hypot(...target.map((v, i) => v - middle[i]));
    const origin = target.map((v, i) => v - along[i] * reach) as [number, number, number];
    this.host.beforePick();
    return this.host.port.pickRay(origin, along)[0]?.point ?? null;
  }
}

export function reducedMotion(): boolean {
  return globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true;
}

/** The motion smoothing in force: the option's, or none where the user asks for reduced motion. */
export function smoothing(options: ViewerOptions): ViewerOptions['motionSmoothing'] {
  return reducedMotion() ? 'none' : options.motionSmoothing;
}
