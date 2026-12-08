// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Animated camera moves, as the view cube and home button make (DESIGN.md §8.1.4): the camera goes
// to a view over a time, eased in and out. Any other change to the view, as the user's input, ends
// the move where it is.

import { type Camera, type CameraState, cameraState } from './camera.ts';
import { sameView } from './home.ts';
import { interpolateView, smoothstep } from './smoothing.ts';

/** Runs `step` once a frame, with the frame's time in ms, until it returns false. */
export type Animate = (step: (now: number) => boolean) => void;

export class CameraMoves {
  private readonly camera: Camera;
  private readonly animate: Animate;
  /** The move running, and the view it last set. */
  private move: {
    from: CameraState;
    to: CameraState;
    start: number;
    duration: number;
    last: CameraState;
  } | null = null;

  constructor(camera: Camera, animate: Animate) {
    this.camera = camera;
    this.animate = animate;
  }

  /** Moves the camera to `view` over `duration` ms; at once when `duration` is 0. */
  to(view: CameraState, duration: number): void {
    this.finish();
    if (duration <= 0) {
      this.camera.setState(view);
      return;
    }
    const from = cameraState(this.camera);
    const move = { from, to: view, start: performance.now(), duration, last: from };
    this.move = move;
    this.animate((now) => {
      if (this.move !== move) {
        return false;
      }
      if (!sameView(cameraState(this.camera), move.last)) {
        this.move = null;
        return false;
      }
      const t = Math.min(1, Math.max(0, (now - move.start) / move.duration));
      this.camera.setState(interpolateView(move.from, move.to, smoothstep(t)));
      move.last = cameraState(this.camera);
      if (t >= 1) {
        this.move = null;
      }
      return t < 1;
    });
  }

  /** Where the running move ends, or `null` when none runs. */
  get end(): CameraState | null {
    const move = this.move;
    return move && sameView(cameraState(this.camera), move.last) ? move.to : null;
  }

  /** Stops a running move where it is. */
  cancel(): void {
    this.move = null;
  }

  /** Ends a running move at its end, unless the view has changed since it last moved it. */
  finish(): void {
    const move = this.move;
    this.move = null;
    if (move && sameView(cameraState(this.camera), move.last)) {
      this.camera.setState(move.to);
    }
  }
}
