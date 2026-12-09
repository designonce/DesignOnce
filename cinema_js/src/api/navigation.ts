// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The camera's controls behind one interface: the input, the eased moves of the view cube and
// `home()`, the home steps and the zoom limits. `PageNavigation` runs them in TypeScript from the
// page's input.

import { type Camera, type CameraState, cameraState } from '../core/camera.ts';
import { CameraMoves } from '../core/camera-moves.ts';
import { Controls } from '../core/controls.ts';
import { type HomeStep, HomeSteps } from '../core/home.ts';
import { namedView } from '../core/navigation.ts';
import type { ViewerOptions } from '../core/options.ts';
import { pixelRay } from '../core/projection.ts';
import { SMOOTHING } from '../core/smoothing.ts';
import type { HeightLimits } from '../core/view-limits.ts';
import type { Box } from '../core/views.ts';
import type { PortInput, RenderPort } from './port.ts';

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
  /** Input from the canvas. Clicks are not given. */
  input(input: Exclude<PortInput, { type: 'click' }>): void;
  /** Stops each running move, inertia and spin at the current camera. */
  stop(): void;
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
};

/** The controls in TypeScript, from the page's input. */
export class PageNavigation implements Navigation {
  private readonly host: NavigationHost;
  private readonly controller: Controls;
  private readonly moves: CameraMoves;
  private readonly homeSteps = new HomeSteps();
  private animating = false;
  private disposed = false;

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
    this.animate();
  }

  setControls(options: ViewerOptions): void {
    if (!options.motionGizmo) {
      this.host.port.setOrbitRings(null);
    }
    if (options.spin !== this.controller.spin) {
      this.controller.spin = options.spin;
      this.animate();
    }
  }

  moveTo(view: CameraState, kind: MoveKind): void {
    const timing = SMOOTHING[smoothing(this.host.options())];
    this.moves.to(view, kind === 'roll' ? timing.rollMs : timing.viewMs);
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

  input(input: Exclude<PortInput, { type: 'click' | 'pointerleave' }>): void {
    if (this.disposed) {
      return;
    }
    this.controller.handle(input, performance.now());
    this.animate();
  }

  stop(): void {
    this.moves.cancel();
    this.controller.stop();
  }

  dispose(): void {
    this.disposed = true;
  }

  /** Runs the controls' eased moves, spin and smoothed input, one step a frame, while any runs. */
  private animate(): void {
    if (this.animating || !this.controller.running) {
      return;
    }
    this.animating = true;
    this.host.port.animate((now) => {
      const more = !this.disposed && this.controller.step(now);
      this.animating = more;
      return more;
    });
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
