// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `viewer.home()` and the view cube's home button, a step a call (DESIGN.md §8.1.3): the first
// turns the view to the home direction, keeping the pan and zoom; the second centres the model,
// keeping the zoom; the third fits the zoom. A step that would change nothing is passed over. Any
// other change to the view starts the steps again.

import { type Camera, type CameraState, cameraState } from './camera.ts';
import { dot, normalize } from './vec3.ts';
import type { Vec3Like } from './views.ts';

export type HomeStep = 'orientation' | 'position' | 'zoom';

const STEPS: readonly HomeStep[] = ['orientation', 'position', 'zoom'];

/** The home view's direction and up. */
export type HomeView = { direction: Vec3Like; up: Vec3Like };

export class HomeSteps {
  /** Where the next call starts in `STEPS`. */
  private from = 0;
  /** The view the last step ends at; another view means the user moved since. */
  private left: CameraState | null = null;

  /**
   * Takes the next step on `camera`, through `apply`, which moves it at once or over a time.
   * Returns the step taken, or `null` when nothing is left to reset.
   */
  take(
    camera: Camera,
    home: HomeView,
    apply: (view: CameraState) => void = (view) => camera.setState(view),
  ): HomeStep | null {
    const next = this.plan(camera, home);
    if (!next) {
      this.from = 0;
      this.left = cameraState(camera);
      return null;
    }
    apply(next.view);
    this.from = STEPS.indexOf(next.step) + 1;
    this.left = next.view;
    return next.step;
  }

  /**
   * The step the next `take` would take from `current` (the camera's view, or where a running move
   * ends); `orientation` when nothing is left to reset.
   */
  next(camera: Camera, home: HomeView, current = cameraState(camera)): HomeStep {
    return this.plan(camera, home, current)?.step ?? 'orientation';
  }

  private plan(
    camera: Camera,
    home: HomeView,
    current = cameraState(camera),
  ): { step: HomeStep; view: CameraState } | null {
    const start = this.left && sameView(current, this.left) ? this.from : 0;
    const fitted = camera.fittedState();
    const views: Record<HomeStep, CameraState | null> = {
      orientation: { ...current, direction: home.direction, up: home.up },
      position: fitted && { ...current, target: fitted.target },
      zoom: fitted && {
        ...current,
        height: fitted.height,
        ...(current.projection === 'perspective' ? { distance: fitted.distance } : {}),
      },
    };
    for (const step of STEPS.slice(start)) {
      const view = views[step];
      if (view && !sameView(view, current)) {
        return { step, view };
      }
    }
    return null;
  }
}

/**
 * Whether two views show the same picture: the same direction, up and height, and the same target
 * but for its depth along the view, which in orthographic changes nothing on the screen (the
 * controls move it after every input).
 */
export function sameView(a: CameraState, b: CameraState): boolean {
  const close = (x: readonly number[], y: readonly number[], tolerance: number) =>
    x.every((v, i) => Math.abs(v - y[i]) <= tolerance);
  const scale = Math.max(a.height, b.height, 1e-12);
  if (
    !close(normalize(a.direction), normalize(b.direction), 1e-9) ||
    !close(upright(a), upright(b), 1e-9) ||
    Math.abs(a.height - b.height) > 1e-9 * scale
  ) {
    return false;
  }
  if (
    a.projection !== b.projection ||
    (a.projection === 'perspective' &&
      (Math.abs((a.distance as number) - (b.distance as number)) >
        1e-9 * Math.max(a.distance as number, b.distance as number) ||
        a.fov !== b.fov ||
        a.filmGauge !== b.filmGauge ||
        a.filmOffset !== b.filmOffset ||
        JSON.stringify(a.viewOffset) !== JSON.stringify(b.viewOffset)))
  )
    return false;
  const d = normalize(a.direction);
  const offset = a.target.map((v, i) => v - b.target[i]);
  const along = dot(offset, d);
  const sideways = offset.map((v, i) => v - along * d[i]);
  return (
    Math.hypot(...sideways) <= 1e-9 * scale &&
    (a.projection !== 'perspective' || Math.abs(along) <= 1e-9 * scale)
  );
}

/** The view's up at right angles to its direction, as the camera keeps it. */
const upright = (state: CameraState) => {
  const d = normalize(state.direction);
  const along = dot(state.up, d);
  return normalize(state.up.map((v, i) => v - along * d[i]));
};
