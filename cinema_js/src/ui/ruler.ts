// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ruler: an SVG bar and an HTML label over the canvas, laid out by
// core/ruler.ts from the camera's height and the viewer's size. Captures leave it out, as the canvas
// alone is drawn.

import { type RulerUnit, rulerLabel, rulerLayout } from '../core/ruler.ts';

const SVG = 'http://www.w3.org/2000/svg';

export class Ruler {
  private readonly element = document.createElement('div');
  private readonly svg = document.createElementNS(SVG, 'svg');
  private readonly label = document.createElement('span');
  private readonly holder: HTMLElement;
  private readonly observer: ResizeObserver | undefined;
  private on = false;
  private unit: RulerUnit = 'mm';
  private height = 0;

  constructor(holder: HTMLElement) {
    this.holder = holder;
    this.element.className = 'golf-scale-ruler';
    this.element.setAttribute('role', 'img');
    this.element.style.cssText =
      'position:absolute;inset:0;pointer-events:none;color:var(--golf-text,#1a1a1f);display:none';
    this.svg.style.cssText = 'position:absolute;inset:0;width:100%;height:100%;overflow:visible';
    this.label.style.cssText =
      'position:absolute;font:500 11px/1 var(--golf-font-display,system-ui,sans-serif);white-space:nowrap';
    this.element.append(this.svg, this.label);
    holder.append(this.element);
    if (typeof ResizeObserver !== 'undefined') {
      this.observer = new ResizeObserver(() => this.draw());
      this.observer.observe(holder);
    }
  }

  /** Shows or hides the ruler, in `unit`. */
  set(on: boolean, unit: RulerUnit): void {
    this.on = on;
    this.unit = unit;
    this.draw();
  }

  /** Lays the ruler out again for a camera `height` mm high. */
  setCameraHeight(height: number): void {
    this.height = height;
    if (this.on) this.draw();
  }

  dispose(): void {
    this.observer?.disconnect();
    this.element.remove();
  }

  private draw(): void {
    const layout = this.on
      ? rulerLayout(this.unit, this.height, this.holder.clientWidth, this.holder.clientHeight)
      : null;
    this.element.style.display = layout ? 'block' : 'none';
    if (!layout) return;
    const [x0, y] = layout.start;
    const [x1] = layout.end;
    const ticks = [
      [x0, layout.endTick],
      [x1, layout.endTick],
      ...Array.from({ length: layout.minorTicks }, (_, i) => [
        x0 + ((x1 - x0) * (i + 1)) / (layout.minorTicks + 1),
        layout.minorTick,
      ]),
    ];
    const path = [`M${x0} ${y}H${x1}`, ...ticks.map(([x, h]) => `M${x} ${y}V${y - h}`)].join('');
    this.svg.innerHTML = `<path d="${path}" stroke="currentColor" stroke-width="1" fill="none" shape-rendering="crispEdges"/>`;
    const text = rulerLabel(layout);
    this.label.textContent = text;
    this.label.style.left = `${x0}px`;
    this.label.style.top = `${y + 5}px`;
    this.element.setAttribute('aria-label', `Scale: the bar is ${text}`);
  }
}
