// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Object3D } from 'three';
import type { TransformControls } from 'three/examples/jsm/controls/TransformControls.js';
import type { Point2 } from '../core/actions.ts';
import type { PointerInput } from '../core/input.ts';

/** A specific external control selected at press time. */
export type HandleClaim = { id: string; kind: 'reference-gizmo' | 'section'; index: number };
export type HandleControl = {
  hit(at: Point2): boolean;
  begin(input: PointerInput): void;
  update(input: PointerInput): void;
  end(input: PointerInput, cancel: boolean): void;
};

/** Selects a single control for a pointer until release or cancellation. */
export class TransformInput {
  private readonly controls = new Map<string, { claim: HandleClaim; control: HandleControl }>();
  private owner:
    | { id: number; claim: HandleClaim; control: HandleControl; last: PointerInput }
    | undefined;
  add(claim: HandleClaim, control: HandleControl): void {
    this.controls.set(claim.id, { claim, control });
  }

  remove(id: string): void {
    if (this.owner?.claim.id === id) this.end(this.owner.last, true);
    this.controls.delete(id);
  }

  probe(at: Point2): readonly HandleClaim[] {
    if (this.owner) return [this.owner.claim];
    return [...this.controls.values()]
      .filter(({ control }) => control.hit(at))
      .sort((a, b) =>
        a.claim.kind === b.claim.kind
          ? a.claim.index - b.claim.index
          : a.claim.kind === 'reference-gizmo'
            ? -1
            : 1,
      )
      .map(({ claim }) => claim);
  }

  begin(claim: HandleClaim, input: PointerInput): void {
    if (this.owner || input.button !== 0) return;
    const entry = this.controls.get(claim.id);
    if (!entry || entry.claim !== claim) return;
    this.owner = { id: input.id, claim, control: entry.control, last: input };
    entry.control.begin(input);
  }

  update(input: PointerInput): void {
    if (!this.owner || input.id !== this.owner.id) return;
    this.owner.last = input;
    this.owner.control.update(input);
  }

  end(input: PointerInput, cancel: boolean): void {
    if (!this.owner || input.id !== this.owner.id) return;
    const owner = this.owner;
    this.owner = undefined;
    owner.control.end(input, cancel);
  }

  get active(): boolean {
    return !!this.owner;
  }
  get activeClaim(): HandleClaim | undefined {
    return this.owner?.claim;
  }
  get pointerId(): number | undefined {
    return this.owner?.id;
  }

  cancel(): boolean {
    if (!this.owner) return false;
    this.end(this.owner.last, true);
    return true;
  }

  dispose(): void {
    this.cancel();
    this.controls.clear();
  }
}

/** Use only public TransformControls methods; the control never listens to the canvas itself. */
export function threeControl(
  control: TransformControls,
  proxy: Object3D,
  rect: () => { left: number; top: number; width: number; height: number },
  sync: () => void,
  onCancel: () => void = () => {},
): HandleControl {
  control.disconnect();
  const point = (at: Point2, button = 0): PointerEvent => {
    const r = rect();
    return {
      x: ((at[0] - r.left) / r.width) * 2 - 1,
      y: 1 - ((at[1] - r.top) / r.height) * 2,
      button,
    } as PointerEvent;
  };
  let original:
    | {
        position: Object3D['position'];
        quaternion: Object3D['quaternion'];
        scale: Object3D['scale'];
      }
    | undefined;
  return {
    hit(at) {
      sync();
      control.pointerHover(point(at));
      return control.axis !== null;
    },
    begin(input) {
      sync();
      original = {
        position: proxy.position.clone(),
        quaternion: proxy.quaternion.clone(),
        scale: proxy.scale.clone(),
      };
      control.pointerHover(point([input.x + rect().left, input.y + rect().top]));
      control.pointerDown(point([input.x + rect().left, input.y + rect().top], input.button));
    },
    update(input) {
      control.pointerMove(point([input.x + rect().left, input.y + rect().top], -1));
    },
    end(input, cancel) {
      if (cancel && original) {
        proxy.position.copy(original.position);
        proxy.quaternion.copy(original.quaternion);
        proxy.scale.copy(original.scale);
        proxy.updateMatrixWorld();
        onCancel();
      }
      original = undefined;
      control.pointerUp(point([input.x + rect().left, input.y + rect().top], input.button));
      control.axis = null;
    },
  };
}
