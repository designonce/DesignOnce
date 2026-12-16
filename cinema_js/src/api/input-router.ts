// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Action, CameraGesture, CameraPress, Point2 } from '../core/actions.ts';
import type { InputBinding } from '../core/binding-types.ts';
import { type BindingSample, matchBinding } from '../core/bindings.ts';
import { GestureResolver } from '../core/gestures.ts';
import type { PointerInput } from '../core/input.ts';
import type { HandleClaim } from '../render/transform-input.ts';
import type { InputResult, PortInput } from './port.ts';

/** One owner handles a canvas command. Camera and reference input remain private adapters. */
export class InputRouter {
  private disposed = false;
  // Keep pending owners only until release; a late adapter click is suppressed separately.
  private readonly presses = new Map<number, 'measure' | 'canvas' | 'handle' | 'cancelled'>();
  private handleId: number | undefined;
  private readonly suppressed = new Set<number>();
  private readonly gestures: GestureResolver;
  private readonly owners: {
    measureActive(): boolean;
    measureAt(at: Point2, input: PortInput): void;
    cancelMeasure(): boolean;
    cancelSection?(): boolean;
    canvas(input: PortInput): InputResult;
    cameraAction?(action: Action, now: number): boolean;
    preparePress?(press: CameraPress): CameraGesture;
    boxPress?(input: PointerInput): boolean;
    referenceActive?(): boolean;
    selectionActive?(): boolean;
    boxActive?(): boolean;
    cameraActive?(): boolean;
    bindings?(): readonly InputBinding[];
    group?(): import('../api/groups.ts').GroupColour;
    referenceModes?(): import('../core/actions.ts').ReferenceModes;
    boxModes?(): import('../core/actions.ts').BoxModes;
    toggledMode?(mode: import('../core/actions.ts').ModeName): boolean;
    action?(action: Action, input: PortInput): InputResult;
    platform?: 'macos' | 'other';
    handles?: {
      probe(at: readonly [number, number]): readonly HandleClaim[];
      begin(claim: HandleClaim, input: PointerInput): void;
      update(input: PointerInput): void;
      end(input: PointerInput, cancel: boolean): void;
      cancel(): boolean;
    };
  };
  constructor(owners: InputRouter['owners']) {
    this.owners = owners;
    this.gestures = new GestureResolver({
      bindings: () => this.owners.bindings?.() ?? [],
      platform: this.owners.platform ?? 'other',
      group: () => this.owners.group?.() ?? 'orange',
      referenceModes: () =>
        this.owners.referenceModes?.() ?? { chain: false, snap: false, kind: 'point' },
      boxModes: () => this.owners.boxModes?.() ?? { xray: false, inclusive: false },
      toggledMode: (mode) => this.owners.toggledMode?.(mode) ?? false,
      contexts: (phase, copyOnly) => this.contexts(phase, copyOnly),
      preparePress: (press) =>
        this.owners.preparePress?.(press) ?? { ...press, pivot: [0, 0, 0], cursorHit: null },
      cameraEnabled: () => this.owners.cameraActive?.() !== false,
      boxPress: (input) => this.owners.boxPress?.(input) ?? false,
    });
  }

  private contexts(phase: BindingSample['phase'], copyOnly = false): BindingSample['context'][] {
    const contexts: BindingSample['context'][] = [];
    // A measurement tap belongs to the tool, even if its binding was removed.
    if (phase === 'tap' && this.owners.measureActive()) return ['measure'];
    if (this.owners.measureActive()) contexts.push('measure');
    if (this.owners.referenceActive?.()) contexts.push('reference');
    if (this.owners.boxActive?.()) contexts.push('boxSelection');
    if (
      (copyOnly || !this.owners.referenceActive?.()) &&
      (copyOnly || this.owners.selectionActive?.())
    )
      contexts.push('selection');
    // Wheel and keyboard navigation stay available while a tool owns canvas taps.
    const toolOwnsTap =
      phase === 'tap' && (this.owners.measureActive() || this.owners.referenceActive?.());
    if (!toolOwnsTap && this.owners.cameraActive?.() !== false) contexts.push('canvas');
    return contexts;
  }

  private dispatch(actions: readonly Action[], input: PortInput, now: number): boolean {
    for (const action of actions) {
      if (action.type === 'measureFace') {
        this.owners.measureAt(action.payload.at, input);
        return true;
      }
      if (
        action.type === 'orbit' ||
        action.type === 'orbitConstrained' ||
        action.type === 'pan' ||
        action.type === 'roll' ||
        action.type === 'zoomDrag' ||
        action.type === 'transformTouch' ||
        action.type === 'zoom' ||
        action.type === 'turn' ||
        action.type === 'panStep' ||
        action.type === 'zoomStep' ||
        action.type === 'setView' ||
        action.type === 'rollView' ||
        action.type === 'fit' ||
        action.type === 'home' ||
        action.type === 'toggleSpin' ||
        action.type === 'stopMotion'
      ) {
        if (
          this.owners.cameraAction?.(action, now) ??
          this.owners.action?.(action, input).consumed ??
          false
        )
          return true;
        continue;
      }
      if ((this.owners.action?.(action, input) ?? this.owners.canvas(input)).consumed) return true;
    }
    return false;
  }

  /** The page can route a copy shortcut through the same binding and claim as canvas input. */
  copy(input: Extract<PortInput, { type: 'keydown' }>): InputResult {
    if (this.disposed || input.repeat) return { consumed: false };
    const now = performance.now();
    return { consumed: this.dispatch(this.gestures.handle(input, now, true), input, now) };
  }

  handle(input: PortInput, now: number): InputResult {
    if (this.disposed) return { consumed: false };
    if (
      input.type === 'keydown' &&
      input.key === 'Escape' &&
      this.handleId !== undefined &&
      this.contexts('key').some((context) => {
        const action = matchBinding(this.owners.bindings?.() ?? [], {
          device: 'keyboard',
          phase: 'key',
          context,
          key: input.key,
          keyState: 'down',
          buttons: 0,
          pointerCount: 0,
          modifiers: input,
          repeat: input.repeat,
          platform: this.owners.platform ?? 'other',
        })?.command.action;
        return action === 'cancel' || action === 'clearMeasure';
      })
    ) {
      this.owners.handles?.cancel();
      this.presses.set(this.handleId, 'cancelled');
      this.handleId = undefined;
      return { consumed: true };
    }
    if (input.type === 'keydown' && input.key === 'Escape' && this.owners.cancelSection?.())
      return { consumed: true };
    if (input.type === 'blur' && this.handleId !== undefined) {
      this.owners.handles?.cancel();
      this.handleId = undefined;
    }
    if (
      this.handleId !== undefined &&
      'id' in input &&
      input.id !== this.handleId &&
      input.type !== 'click'
    ) {
      if (input.type === 'pointerdown') this.presses.set(input.id, 'cancelled');
      return { consumed: true };
    }
    if (
      (input.type === 'pointermove' || input.type === 'pointerup') &&
      this.presses.get(input.id) === 'cancelled'
    ) {
      if (input.type === 'pointerup') {
        this.presses.delete(input.id);
        this.suppressed.add(input.id);
      }
      return { consumed: true };
    }
    if ('id' in input && this.handleId === input.id && input.type === 'pointerdown')
      return { consumed: true };
    if (input.type === 'pointermove' && !this.presses.has(input.id) && this.handleId === undefined)
      this.owners.handles?.probe([input.x, input.y]);
    if (input.type === 'pointerdown' && input.button === 0 && this.handleId === undefined) {
      this.presses.delete(input.id);
      this.suppressed.delete(input.id);
      const claim = this.owners.handles?.probe([input.x, input.y])[0];
      if (claim) {
        this.handleId = input.id;
        this.presses.set(input.id, 'handle');
        this.owners.handles?.begin(claim, input);
        return { consumed: true };
      }
    }
    if ('id' in input && this.handleId === input.id && input.type === 'pointermove') {
      this.owners.handles?.update(input);
      return { consumed: true };
    }
    if (
      'id' in input &&
      this.handleId === input.id &&
      (input.type === 'pointerup' || input.type === 'pointercancel')
    ) {
      this.owners.handles?.end(input, input.type === 'pointercancel');
      this.handleId = undefined;
      this.presses.delete(input.id);
      this.suppressed.add(input.id);
      return { consumed: true };
    }
    if (input.type === 'pointerdown' && input.button === 0) {
      const owner = this.owners.measureActive() ? 'measure' : 'canvas';
      this.presses.set(input.id, owner);
      // Keep the press for the measure tap, but let a bound selection box reach the canvas.
      if (owner === 'measure' && !this.owners.boxPress?.(input)) return { consumed: true };
    }
    if (input.type === 'pointercancel') {
      this.presses.delete(input.id);
      this.suppressed.add(input.id);
      this.gestures.cancel(input.id);
    } else if (input.type === 'blur') {
      this.cancelAll();
      for (const id of this.presses.keys()) this.suppressed.add(id);
      this.presses.clear();
    } else if (
      'id' in input &&
      input.type !== 'click' &&
      input.type !== 'pointerdown' &&
      this.presses.get(input.id) === 'measure' &&
      !this.owners.boxActive?.()
    ) {
      return { consumed: true };
    }
    if (
      input.type === 'pointerdown' ||
      input.type === 'pointermove' ||
      input.type === 'pointerup'
    ) {
      const actions = this.gestures.handle(
        input,
        now,
        false,
        input.type === 'pointerup' && input.device === 'touch',
      );
      // The resolver saves touch taps for the adapter click, with client coordinates.
      const pendingTap = input.type === 'pointerup' && input.device === 'touch';
      const matched = this.dispatch(actions, input, now);
      if (
        matched &&
        input.type === 'pointerdown' &&
        actions.some(
          (action) =>
            action.type !== 'orbit' &&
            action.type !== 'orbitConstrained' &&
            action.type !== 'pan' &&
            action.type !== 'roll' &&
            action.type !== 'zoomDrag' &&
            action.type !== 'transformTouch',
        )
      ) {
        this.gestures.suppressTap(input.id);
        this.suppressed.add(input.id);
      }
      if (pendingTap && actions.some((action) => action.type === 'transformTouch'))
        this.suppressed.add(input.id);
      if (input.type === 'pointerup' && input.button !== 0) this.suppressed.delete(input.id);
      if (matched) {
        if (
          actions.some(
            (action) =>
              action.type === 'transformTouch' ||
              action.type === 'orbit' ||
              action.type === 'orbitConstrained' ||
              action.type === 'pan' ||
              action.type === 'roll' ||
              action.type === 'zoomDrag',
          )
        )
          this.owners.canvas(input);
        return { consumed: true };
      }
    }
    if (input.type === 'click' && this.suppressed.delete(input.id)) {
      this.presses.delete(input.id);
      return { consumed: true };
    }
    if (input.type === 'click' && input.button === 0) {
      const owner = this.presses.get(input.id);
      this.presses.delete(input.id);
      if (
        owner === 'cancelled' ||
        owner === 'handle' ||
        (owner === 'canvas' && this.owners.measureActive())
      )
        return { consumed: true };
      if (owner === 'measure' || (owner === undefined && this.owners.measureActive())) {
        if (!this.owners.measureActive()) return { consumed: true };
        return { consumed: this.dispatch(this.gestures.handle(input, now), input, now) };
      }
    }
    const routed =
      input.type === 'click' ||
      input.type === 'wheel' ||
      input.type === 'keydown' ||
      input.type === 'keyup'
        ? this.dispatch(this.gestures.handle(input, now), input, now)
        : false;
    if (routed) return { consumed: true };
    if (input.type === 'keydown' && input.key === 'Escape') return { consumed: false };
    // A click with no claimed binding must not enter the old raw pick path.
    if (input.type === 'click') return { consumed: false };
    return this.owners.canvas(input);
  }

  /** A port-side gizmo replacement ended the handle without a pointer release. */
  handleCancelled(): void {
    if (this.disposed || this.handleId === undefined) return;
    this.presses.set(this.handleId, 'cancelled');
    this.handleId = undefined;
  }

  /** Prevent releases from reaching a different tool after a mode or option change. */
  cancelPending(): void {
    if (this.handleId !== undefined) {
      this.owners.handles?.cancel();
      this.presses.set(this.handleId, 'cancelled');
      this.handleId = undefined;
    }
    this.gestures.cancel();

    for (const id of this.presses.keys()) this.presses.set(id, 'cancelled');
  }

  cancelAll(): void {
    this.cancelPending();
    if (this.owners.measureActive()) this.owners.cancelMeasure();
  }

  dispose(): void {
    if (this.disposed) return;
    this.cancelAll();
    this.presses.clear();
    this.gestures.dispose();
    this.disposed = true;
  }
}
