// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Tours (Cinema's `addTour`): steps a page walks through, each with a view, a selection, styles,
// overlay shapes, a title and text. A step's styles last while it is shown: the styles of the
// targets it styled are put back as they were when it moves on or stops; other styles are not
// touched. A small panel over the viewer shows the
// step's title and text, with Previous, Next and Close buttons; `panel: false` leaves it out, for a
// page that draws its own.

import { type Camera, cameraState, type FitTarget } from '../core/camera.ts';
import { invalid } from '../core/errors.ts';
import type { Shape } from '../core/shapes.ts';
import type { ViewName } from '../core/views.ts';
import { type OwnStyles, ownStyles, restoreOwnStyles, type Styled } from './model.ts';
import type { Selectable } from './viewer.ts';

export type TourStep = {
  title?: string;
  text?: string;
  /** A named view to turn to, fitted to `fit` (everything by default). */
  view?: ViewName;
  /** What `view` fits: a model, node, instance or selection. */
  fit?: FitTarget;
  /** A camera to take, in place of `view`. */
  camera?: Camera;
  /** What to select; the selection is cleared for a step without it. */
  select?: readonly Selectable[];
  /** Styles for this step only: on a model, node, instance or selection. */
  style?: ReadonlyArray<{ target: Styled; style: Record<string, unknown> }>;
  /** Overlay shapes for this step only. */
  overlays?: readonly Shape[];
};

export type TourOptions = {
  /** Draws the panel with the title, text and buttons; `true` by default. */
  panel?: boolean;
  /** Called with the step's index each time a step is shown, and `-1` when the tour stops. */
  onStep?: (index: number) => void;
};

/** What a tour needs of its viewer. */
export type TourHost = {
  element: HTMLElement;
  camera: Camera;
  select(targets: readonly Selectable[] | null): void;
  setOverlay(name: string, shapes: readonly Shape[] | null): unknown;
  /** Called once when the tour is removed. */
  removed(tour: Tour): void;
};

let next = 0;

export class Tour {
  private readonly host: TourHost;
  private readonly steps: TourStep[];
  private readonly options: TourOptions;
  private readonly overlay = `tour:${++next}`;
  private at = -1;
  /** The own styles of the targets the shown step styled, as they were before it. */
  private before: OwnStyles[] = [];
  private panel: TourPanel | null = null;
  private removed = false;

  constructor(host: TourHost, steps: readonly TourStep[], options: TourOptions = {}) {
    if (!Array.isArray(steps) || steps.length === 0)
      throw invalid('addTour', 'needs one or more steps');
    this.host = host;
    this.steps = [...steps];
    this.options = options;
  }

  /** The step shown, or `-1` when the tour is not running. */
  get step(): number {
    return this.at;
  }

  get length(): number {
    return this.steps.length;
  }

  /** Shows step `index`. */
  go(index: number): this {
    if (this.removed) throw invalid('tour', 'is removed');
    if (!Number.isInteger(index) || index < 0 || index >= this.steps.length) {
      throw invalid('tour.go', `needs a step from 0 to ${this.steps.length - 1}`);
    }
    const step = this.steps[index];
    this.putBack();
    this.at = index;
    for (const { target, style } of step.style ?? []) {
      this.before.push(ownStyles(target, Object.keys(style)));
      target.style({ ...style, duration: 0 });
    }
    this.host.select(step.select ? [...step.select] : null);
    this.host.setOverlay(this.overlay, step.overlays ?? null);
    if (step.camera) this.host.camera.setState(cameraState(step.camera));
    else if (step.view)
      this.host.camera.setView(step.view, step.fit ? { fit: step.fit as never } : {});
    if (this.options.panel !== false) {
      this.panel ??= new TourPanel(this.host.element, this);
      this.panel.show(step, index, this.steps.length);
    }
    this.options.onStep?.(index);
    return this;
  }

  /** Shows the next step; at the last, stays there. */
  next(): this {
    return this.go(Math.min(this.at + 1, this.steps.length - 1));
  }

  /** Shows the step before; at the first, stays there. */
  previous(): this {
    return this.go(Math.max(this.at - 1, 0));
  }

  /** Stops the tour: its styles, selection and shapes go, and the panel hides. */
  stop(): this {
    if (this.at < 0) return this;
    this.putBack();
    this.host.select(null);
    this.host.setOverlay(this.overlay, null);
    this.panel?.hide();
    this.at = -1;
    this.options.onStep?.(-1);
    return this;
  }

  /** Stops the tour and takes its panel away. */
  remove(): void {
    if (this.removed) return;
    this.stop();
    this.panel?.dispose();
    this.removed = true;
    this.host.removed(this);
  }

  /** Puts back the styles the shown step changed, last changed first. */
  private putBack(): void {
    for (const saved of this.before.reverse()) restoreOwnStyles(saved);
    this.before = [];
  }
}

/** The panel: title, text, step count, and Previous, Next and Close buttons. */
class TourPanel {
  private readonly element = document.createElement('section');
  private readonly title = document.createElement('h2');
  private readonly text = document.createElement('p');
  private readonly count = document.createElement('span');
  private readonly previous = document.createElement('button');
  private readonly next = document.createElement('button');
  private readonly close = document.createElement('button');

  constructor(host: HTMLElement, tour: Tour) {
    this.element.className = 'golf-tour';
    this.element.setAttribute('aria-label', 'Tour');
    this.element.style.cssText = [
      'position:absolute;left:50%;bottom:16px;transform:translateX(-50%);z-index:3',
      'max-width:min(420px,calc(100% - 32px));box-sizing:border-box;padding:12px 14px',
      'background:var(--golf-surface,#fff);color:var(--golf-text,#1a1a1f)',
      'border:1.5px solid var(--golf-control-border,#c8ccd0);box-shadow:var(--golf-shadow-sm,0 1px 3px #0003)',
      'font:13px/1.45 var(--golf-font-body,system-ui,sans-serif)',
    ].join(';');
    this.title.style.cssText =
      'margin:0 0 4px;font:600 14px/1.3 var(--golf-font-display,system-ui,sans-serif)';
    this.text.style.cssText = 'margin:0 0 10px';
    const row = document.createElement('div');
    row.style.cssText = 'display:flex;gap:8px;align-items:center';
    this.count.style.cssText = 'margin-right:auto;font-variant-numeric:tabular-nums;opacity:.75';
    this.count.setAttribute('aria-live', 'polite');
    const close = this.close;
    for (const [button, label, act] of [
      [this.previous, 'Previous', () => tour.previous()],
      [this.next, 'Next', () => tour.next()],
      [close, 'Close', () => tour.stop()],
    ] as const) {
      button.type = 'button';
      button.className = 'golf-ui-button';
      button.textContent = label;
      button.addEventListener('click', act);
    }
    row.append(this.count, this.previous, this.next, close);
    this.element.append(this.title, this.text, row);
    this.element.hidden = true;
    host.append(this.element);
  }

  show(step: TourStep, index: number, length: number): void {
    this.title.textContent = step.title ?? '';
    this.title.hidden = !step.title;
    this.text.textContent = step.text ?? '';
    this.text.hidden = !step.text;
    this.count.textContent = `${index + 1} / ${length}`;
    // A button about to be disabled loses its focus: it goes to the other one, or to Close.
    const focused = this.element.ownerDocument?.activeElement;
    this.previous.disabled = index === 0;
    this.next.disabled = index === length - 1;
    if (focused === this.next && this.next.disabled) {
      (this.previous.disabled ? this.close : this.previous).focus();
    } else if (focused === this.previous && this.previous.disabled) {
      (this.next.disabled ? this.close : this.next).focus();
    }
    this.element.hidden = false;
  }

  hide(): void {
    // Focus in the panel goes back to the canvas, so the keys still reach the viewer.
    const active = this.element.ownerDocument?.activeElement;
    const had = active != null && this.element.contains?.(active) === true;
    this.element.hidden = true;
    if (had) this.element.parentElement?.querySelector('canvas')?.focus();
  }

  dispose(): void {
    this.element.remove();
  }
}
