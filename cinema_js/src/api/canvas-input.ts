// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Normalize DOM input and recognize clicks without changing camera motion.
import type { PointerInput } from '../core/input.ts';
import type { InputHandler } from './port.ts';

export type CanvasInput = {
  release(): PointerInput;
  detach(): void;
};

export function listenToCanvas(
  holder: HTMLElement,
  canvas: HTMLCanvasElement,
  handler: InputHandler,
): CanvasInput {
  const stop = new AbortController();
  const signal = stop.signal;
  const captured = new Set<number>();
  const down = new Map<
    number,
    { x: number; y: number; moved: boolean; device: PointerInput['device']; suppressed: boolean }
  >();
  let touchSequence = false;
  let claimedButtons = 0;
  let claimedRightPress = false;
  let last = { x: 0, y: 0 };
  let lastPointer: Pick<PointerInput, 'id' | 'device'> = { id: 1, device: 'mouse' };
  const clear = () => {
    captured.clear();
    down.clear();
    touchSequence = false;
    claimedButtons = 0;
    claimedRightPress = false;
  };
  const dragging = () => [...down.values()].some((press) => press.moved);
  const local = (event: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    last = { x: event.clientX - r.left, y: event.clientY - r.top };
    return last;
  };
  const deviceOf = (event: PointerEvent): PointerInput['device'] =>
    event.pointerType === 'touch' || event.pointerType === 'pen' ? event.pointerType : 'mouse';
  const input = (
    type: PointerInput['type'],
    event: PointerEvent,
    at: MouseEvent = event,
  ): PointerInput => {
    const device = deviceOf(event);
    lastPointer = { id: event.pointerId, device };
    return {
      type,
      id: event.pointerId,
      device,
      ...local(at),
      button: event.button,
      buttons: event.buttons,
      shiftKey: event.shiftKey,
      ctrlKey: event.ctrlKey,
      altKey: event.altKey,
      metaKey: event.metaKey,
    } as PointerInput;
  };
  const buttonBit = (button: number) => ({ 0: 1, 1: 4, 2: 2 })[button as 0 | 1 | 2] ?? 0;
  const releaseButton = (bit: number) => {
    claimedButtons &= ~bit;
    if (bit & 2) claimedRightPress = false;
  };
  const claim = (event: PointerEvent, consumed: boolean) => {
    const bit = buttonBit(event.button);
    if (consumed) {
      claimedButtons |= bit;
      canvas.focus();
      globalThis.getSelection?.()?.removeAllRanges();
    } else releaseButton(bit);
    if (bit & 2) claimedRightPress = consumed;
  };
  const pointer = (type: PointerInput['type']) => (event: PointerEvent) => {
    if (type === 'pointerdown') {
      captured.add(event.pointerId);
      try {
        canvas.setPointerCapture(event.pointerId);
      } catch {
        /* Synthetic pointers cannot be captured. */
      }
      if (event.button !== 0) {
        const press = down.get(event.pointerId);
        if (press) press.suppressed = true;
      } else {
        const device = deviceOf(event);
        down.set(event.pointerId, {
          x: event.clientX,
          y: event.clientY,
          moved: false,
          device,
          suppressed: touchSequence || (device === 'mouse' && event.buttons !== 1),
        });
        if (
          device === 'touch' &&
          [...down.values()].filter((press) => press.device === 'touch').length > 1
        ) {
          touchSequence = true;
          for (const press of down.values()) if (press.device === 'touch') press.suppressed = true;
        }
      }
    }
    // DOM sends another mouse button pressed or released as a move with that button.
    if (type === 'pointermove' && event.pointerType === 'mouse' && event.button >= 0) {
      const bit = buttonBit(event.button);
      const pressed = (event.buttons & bit) !== 0;
      const press = down.get(event.pointerId);
      if (press && pressed && event.button !== 0) press.suppressed = true;
      if (press && !pressed && event.button === 0) down.delete(event.pointerId);
      const result = handler(input(pressed ? 'pointerdown' : 'pointerup', event));
      if (pressed) claim(event, result.consumed);
      else releaseButton(bit);
      return;
    }
    const samples =
      type === 'pointermove' && event.pointerType === 'touch'
        ? (event.getCoalescedEvents?.() ?? [])
        : [];
    for (const sample of samples.length ? samples : [event]) {
      const press = down.get(event.pointerId);
      if (
        type === 'pointermove' &&
        press &&
        Math.hypot(sample.clientX - press.x, sample.clientY - press.y) >= 4
      )
        press.moved = true;
      const result = handler(input(type, event, sample));
      if (type === 'pointerdown') claim(event, result.consumed);
    }
    if (type === 'pointerup' || type === 'pointercancel') {
      if (type === 'pointercancel') {
        claimedButtons = 0;
        claimedRightPress = false;
      } else releaseButton(buttonBit(event.button));
      captured.delete(event.pointerId);
      const press = down.get(event.pointerId);
      if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) >= 4)
        press.moved = true;
      if (
        type === 'pointerup' &&
        press &&
        !press.moved &&
        !press.suppressed &&
        event.button === 0
      ) {
        handler({
          type: 'click',
          ...local(event),
          clientX: event.clientX,
          clientY: event.clientY,
          id: event.pointerId,
          device: press.device,
          button: event.button,
          buttons: event.buttons,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
        });
      }
      down.delete(event.pointerId);
      if (![...down.values()].some((press) => press.device === 'touch')) touchSequence = false;
    }
  };
  holder.addEventListener(
    'mousedown',
    (event) => {
      if (event.target === canvas && claimedButtons) event.preventDefault();
    },
    { capture: true, signal },
  );
  canvas.addEventListener(
    'dragstart',
    (event) => {
      if (claimedButtons) event.preventDefault();
    },
    { signal },
  );
  canvas.addEventListener('pointerdown', pointer('pointerdown'), { signal });
  canvas.addEventListener('pointermove', pointer('pointermove'), { signal });
  canvas.addEventListener('pointerleave', () => handler({ type: 'pointerleave' }), { signal });
  canvas.addEventListener('pointerup', pointer('pointerup'), { signal });
  canvas.addEventListener('pointercancel', pointer('pointercancel'), { signal });
  canvas.addEventListener(
    'lostpointercapture',
    (event) => {
      if (!captured.delete(event.pointerId)) return;
      down.delete(event.pointerId);
      claimedButtons = 0;
      claimedRightPress = false;
      if (![...down.values()].some((press) => press.device === 'touch')) touchSequence = false;
      handler(input('pointercancel', event));
    },
    { signal },
  );
  canvas.addEventListener(
    'contextmenu',
    (event) => {
      if (claimedRightPress) event.preventDefault();
      claimedRightPress = false;
    },
    { signal },
  );
  canvas.addEventListener(
    'wheel',
    (event) => {
      const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? canvas.clientHeight : 1;
      if (
        handler({
          type: 'wheel',
          ...local(event),
          deltaY: event.deltaY * scale,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
        }).consumed
      )
        event.preventDefault();
    },
    { passive: false, signal },
  );
  canvas.addEventListener(
    'keydown',
    (event) => {
      if (
        event.target !== canvas ||
        (event.key.toLowerCase() === 'c' &&
          (event.ctrlKey || event.metaKey) &&
          !globalThis.getSelection?.()?.isCollapsed)
      )
        return;
      if (
        handler({
          type: 'keydown',
          key: event.key,
          code: event.code,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
          repeat: event.repeat,
        }).consumed
      )
        event.preventDefault();
    },
    { signal },
  );
  window.addEventListener(
    'keyup',
    (event) => {
      if (
        handler({
          type: 'keyup',
          key: event.key,
          code: event.code,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
          repeat: event.repeat,
        }).consumed &&
        dragging() &&
        event.key === 'Alt'
      )
        event.preventDefault();
    },
    { signal },
  );
  window.addEventListener(
    'blur',
    () => {
      clear();
      handler({ type: 'blur' });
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
      buttons: 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    }),
    detach: () => {
      clear();
      stop.abort();
    },
  };
}
