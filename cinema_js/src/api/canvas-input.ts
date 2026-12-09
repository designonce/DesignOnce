// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The canvas's input as Cinema JS reads it in TypeScript: pointer, wheel and key events become the
// controls' `InputEvent`s, and a press and release that did not move becomes a click.

import type { PointerInput } from '../core/controls.ts';
import type { PortInput } from './port.ts';

/** Listeners on a canvas, and what the last pointer did. */
export type CanvasInput = {
  /** A release of the last pointer where it last was, to end the drag its press began. */
  release(): PointerInput;
  /** Removes every listener. */
  detach(): void;
};

/**
 * Listens to `canvas` and `holder` (the element round the canvas and its controls) and gives each
 * input to `handler`.
 */
export function listenToCanvas(
  holder: HTMLElement,
  canvas: HTMLCanvasElement,
  handler: (input: PortInput) => void,
): CanvasInput {
  const stop = new AbortController();
  const signal = stop.signal;
  let down: { x: number; y: number } | undefined;
  let dragging = false;
  let last = { x: 0, y: 0 };
  let lastPointer: Pick<PointerInput, 'id' | 'device'> = { id: 1, device: 'mouse' };

  const local = (event: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    last = { x: event.clientX - r.left, y: event.clientY - r.top };
    return last;
  };
  /** The pointer's input; a pointer the browser calls neither pen nor touch counts as a mouse. */
  const input = (
    type: PointerInput['type'],
    event: PointerEvent,
    at: MouseEvent = event,
  ): PointerInput => {
    const device: PointerInput['device'] =
      event.pointerType === 'touch' || event.pointerType === 'pen' ? event.pointerType : 'mouse';
    lastPointer = { id: event.pointerId, device };
    return {
      type,
      id: event.pointerId,
      device,
      ...local(at),
      button: event.button,
      shiftKey: event.shiftKey,
      ctrlKey: event.ctrlKey,
      altKey: event.altKey,
      metaKey: event.metaKey,
    };
  };
  const pointer = (type: PointerInput['type']) => (event: PointerEvent) => {
    if (type === 'pointerdown') {
      try {
        canvas.setPointerCapture(event.pointerId);
      } catch {
        // A pointer the browser does not know, as from dispatchEvent: nothing to capture.
      }
      canvas.focus();
    }
    // A second mouse button pressed or released during a drag comes as a move with that button:
    // it goes on as a press or release, so that schemes can use two buttons at once.
    if (type === 'pointermove' && event.pointerType === 'mouse' && event.button >= 0) {
      const bit = ({ 0: 1, 1: 4, 2: 2 } as Record<number, number>)[event.button] ?? 0;
      handler(input((event.buttons & bit) !== 0 ? 'pointerdown' : 'pointerup', event));
      return;
    }
    // A finger's moves go one merged sample at a time, as Cinema's own viewer sends them.
    const samples =
      type === 'pointermove' && event.pointerType === 'touch'
        ? (event.getCoalescedEvents?.() ?? [])
        : [];
    for (const sample of samples.length ? samples : [event]) {
      if (
        type === 'pointermove' &&
        down &&
        Math.hypot(sample.clientX - down.x, sample.clientY - down.y) >= 4
      )
        dragging = true;
      handler(input(type, event, sample));
    }
    if (type === 'pointerup' || type === 'pointercancel') dragging = false;
  };
  // A press that moves the view (on the canvas or the view cube) clears the page's text selection,
  // and its default action, which would start a selection or drag a selected text along, is
  // cancelled. Presses in the measurement panel keep theirs, so its text can still be selected.
  const startsMotion = (target: EventTarget | null) =>
    target === canvas ||
    (typeof Element !== 'undefined' &&
      target instanceof Element &&
      target.closest('.golf-view-cube svg') !== null);
  holder.addEventListener(
    'pointerdown',
    (event) => {
      if (startsMotion(event.target)) {
        globalThis.getSelection?.()?.removeAllRanges();
      }
    },
    { capture: true, signal },
  );
  holder.addEventListener(
    'mousedown',
    (event) => {
      if (startsMotion(event.target)) {
        event.preventDefault();
      }
    },
    { capture: true, signal },
  );
  canvas.addEventListener('dragstart', (event) => event.preventDefault(), { signal });
  canvas.style.userSelect = 'none';
  canvas.addEventListener('pointerdown', pointer('pointerdown'), { signal });
  canvas.addEventListener('pointermove', pointer('pointermove'), { signal });
  canvas.addEventListener('pointerleave', () => handler({ type: 'pointerleave' }), { signal });
  canvas.addEventListener('pointerup', pointer('pointerup'), { signal });
  canvas.addEventListener('pointercancel', pointer('pointercancel'), { signal });
  // Capture taken by another element ends the drag: the canvas will see no release.
  canvas.addEventListener(
    'lostpointercapture',
    (event) => {
      // After a release the buttons are up and there is nothing to end.
      if (event.buttons === 0) return;
      down = undefined;
      dragging = false;
      handler(input('pointercancel', event));
    },
    { signal },
  );
  canvas.addEventListener('contextmenu', (event) => event.preventDefault(), { signal });
  canvas.addEventListener(
    'wheel',
    (event) => {
      event.preventDefault();
      const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? canvas.clientHeight : 1;
      handler({
        type: 'wheel',
        ...local(event),
        deltaY: event.deltaY * scale,
        ctrlKey: event.ctrlKey,
      });
    },
    { passive: false, signal },
  );
  canvas.addEventListener(
    'keydown',
    (event) => {
      // The arrows and Space move the view, and must not also scroll the page.
      if (event.key.startsWith('Arrow') || event.key === ' ' || (dragging && event.key === 'Alt'))
        event.preventDefault();
      handler({
        type: 'keydown',
        key: event.key,
        shiftKey: event.shiftKey,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        metaKey: event.metaKey,
        repeat: event.repeat,
      });
    },
    { signal },
  );
  window.addEventListener(
    'keyup',
    (event) => {
      if (dragging && event.key === 'Alt') event.preventDefault();
      handler({
        type: 'keyup',
        key: event.key,
        shiftKey: event.shiftKey,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        metaKey: event.metaKey,
        repeat: event.repeat,
      });
    },
    { signal },
  );
  window.addEventListener(
    'blur',
    () => {
      down = undefined;
      dragging = false;
      handler({ type: 'blur' });
    },
    { signal },
  );
  canvas.addEventListener(
    'pointerdown',
    (event) => {
      down = { x: event.clientX, y: event.clientY };
    },
    { signal },
  );
  canvas.addEventListener(
    'pointerup',
    (event) => {
      // A click is a press and release that did not move: a drag turns the view instead.
      if (
        down &&
        Math.hypot(event.clientX - down.x, event.clientY - down.y) < 4 &&
        event.button === 0
      ) {
        handler({
          type: 'click',
          ...local(event),
          clientX: event.clientX,
          clientY: event.clientY,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
        });
      }
      down = undefined;
      dragging = false;
    },
    { signal },
  );

  return {
    release: () => ({
      type: 'pointerup',
      id: lastPointer.id,
      device: lastPointer.device,
      ...last,
      button: 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    }),
    detach: () => stop.abort(),
  };
}
