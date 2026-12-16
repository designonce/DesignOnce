// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Moves a viewer's camera smoothly to a new view, as the stage does when the agent renders.
// The user's own navigation always wins: it stops the move where it is.
import { interpolateView } from './cinema.js';

/** How long a move takes, in ms. */
export const MOVE_MS = 500;

/** The move running on each viewer: `interrupt()` stops it where it is, `finish()` at its end. */
const running = new WeakMap();

/**
 * Ends the move running on `viewer` at once, with the camera at its destination; its promise
 * resolves. Does nothing when no move runs. A page that is hidden ends its moves so that none goes
 * on when the page shows again.
 */
export function endMove(viewer) {
  running.get(viewer)?.finish();
}

/**
 * Moves `viewer`'s camera to where `applyDestination()` puts it, over 500 ms, eased in and out.
 * `applyDestination` moves the camera at once (`viewer.camera.setState(view)`, `setView`, `fit`);
 * the camera is put back and then eased there. When the user starts to navigate, or the viewer is
 * disposed, the move stops where it is: the promise resolves, or rejects when `required` is true.
 * A new move on the same viewer interrupts the running one; `endMove(viewer)` ends it at its
 * destination. Under reduced motion the camera goes to the destination at once.
 */
export async function moveCamera(viewer, applyDestination, { required = false } = {}) {
  running.get(viewer)?.interrupt();
  viewer.stopNavigation();
  const from = viewer.getView();
  applyDestination();
  const to = viewer.getView();
  if (globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
  viewer.camera.setState(from);
  await new Promise((resolve, reject) => {
    let start;
    let frame;
    const cleanup = () => {
      cancelAnimationFrame(frame);
      viewer.removeEventListener('navigationstart', interrupt);
      if (running.get(viewer) === move) running.delete(viewer);
    };
    function interrupt() {
      cleanup();
      if (required) reject(new Error('Camera move interrupted. Retry render.'));
      else resolve();
    }
    const step = (now) => {
      start ??= now;
      const t = Math.min(1, (now - start) / MOVE_MS);
      try {
        // A disposed viewer throws here: that ends the move as the user's navigation would.
        viewer.getView();
      } catch {
        interrupt();
        return;
      }
      viewer.camera.setState(t < 1 ? interpolateView(from, to, t * t * (3 - 2 * t)) : to);
      if (t < 1) frame = requestAnimationFrame(step);
      else {
        cleanup();
        resolve();
      }
    };
    function finish() {
      cleanup();
      try {
        viewer.camera.setState(to);
      } catch {
        /* The viewer was disposed. */
      }
      resolve();
    }
    const move = { interrupt, finish };
    viewer.addEventListener('navigationstart', interrupt);
    running.set(viewer, move);
    frame = requestAnimationFrame(step);
  });
}
