// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A note over the view, joined by a line to a point of the model, which follows the camera.

import { hasReportTheme } from '../ui/theme.ts';

export type AnnotationOptions = {
  /** The model point the note is about, in the model's frame. */
  point: readonly number[];
  title?: string;
  /** Buttons for the title bar, before its close button. */
  headerActions?: HTMLElement;
  /** The note's widest, in pixels: 280 by default, and never wider than the view. */
  maxWidth?: number;
  /** Text, or an element the page made. */
  content: string | HTMLElement;
  /** The line's and the title bar's colour. */
  color?: string;
  /** The note's top-left corner in the view, in CSS pixels; by default to the right of the point. */
  position?: { x: number; y: number };
  /** Whether the note has a close button. */
  closable?: boolean;
};

/** What an annotation needs from its viewer. */
export type AnnotationHost = {
  element: HTMLElement;
  screenPosition(point: readonly number[]): { x: number; y: number; visible: boolean };
  onCamera(listener: () => void): () => void;
};

const SVG = 'http://www.w3.org/2000/svg';

export class Annotation {
  readonly element: HTMLElement;
  private readonly line: SVGSVGElement;
  private readonly off: () => void;
  private readonly host: AnnotationHost;
  private point: readonly number[];
  private position: { x: number; y: number } | undefined;
  private closed = false;

  constructor(host: AnnotationHost, options: AnnotationOptions) {
    this.host = host;
    this.point = options.point;
    this.position = options.position;
    const themed = hasReportTheme(host.element);
    const color = options.color ?? (themed ? 'var(--annotation)' : '#3b6fd8');
    this.line = document.createElementNS(SVG, 'svg');
    this.line.setAttribute('class', 'cinema-annotation-line');
    this.line.style.cssText =
      'position:absolute;inset:0;width:100%;height:100%;pointer-events:none';
    const path = document.createElementNS(SVG, 'line');
    // As style, as an attribute may not resolve the theme's `var()`.
    path.style.stroke = color;
    path.setAttribute('stroke-width', '1.5');
    this.line.append(path);
    const dot = document.createElementNS(SVG, 'circle');
    dot.setAttribute('r', '4');
    dot.style.fill = color;
    this.line.append(dot);

    this.element = document.createElement('section');
    this.element.className = 'cinema-annotation';
    this.element.setAttribute('role', 'note');
    this.element.style.cssText = [
      'position:absolute',
      `max-width:min(${options.maxWidth ?? 280}px, calc(100% - 32px))`,
      themed ? 'background:var(--surface)' : 'background:var(--cinema-annotation-background, #fff)',
      themed ? 'color:var(--text)' : 'color:var(--cinema-annotation-text, #1c1c1c)',
      themed ? 'border:var(--border-hair) solid var(--ink)' : `border:1px solid ${color}`,
      ...(themed ? [`border-left:var(--border-selected) solid ${color}`] : []),
      themed ? 'border-radius:0' : 'border-radius:6px',
      themed ? 'box-shadow:var(--shadow-sm)' : 'box-shadow:0 4px 16px rgba(0,0,0,.18)',
      themed
        ? 'font:var(--text-sm)/1.45 var(--font-display)'
        : 'font:13px/1.45 system-ui,sans-serif',
    ].join(';');
    const bar = document.createElement('header');
    bar.style.cssText = `display:flex;gap:8px;align-items:center;padding:4px 8px;background:${themed ? 'transparent' : color};color:${themed ? 'var(--text-muted)' : '#fff'};border-radius:${themed ? '0' : '5px 5px 0 0'};cursor:move;user-select:none`;
    const title = document.createElement('strong');
    title.textContent = options.title ?? 'Note';
    title.style.cssText = 'flex:1;font-size:12px';
    bar.append(title);
    if (options.headerActions) bar.append(options.headerActions);
    if (options.closable ?? true) {
      const close = document.createElement('button');
      close.type = 'button';
      close.textContent = '×';
      close.setAttribute('aria-label', 'Close note');
      close.style.cssText = 'border:0;background:none;color:inherit;font-size:16px;cursor:pointer';
      close.addEventListener('click', () => this.dispose());
      bar.append(close);
    }
    const body = document.createElement('div');
    body.style.cssText = `padding:8px 10px;white-space:${typeof options.content === 'string' ? 'pre-wrap' : 'normal'}`;
    if (typeof options.content === 'string') {
      body.textContent = options.content;
    } else {
      body.append(options.content);
    }
    this.element.append(bar, body);
    this.drag(bar);
    host.element.append(this.line, this.element);
    this.off = host.onCamera(() => this.update());
    this.update();
  }

  /** Moves the note's top-left corner to `x`, `y` in the view. */
  setPosition(x: number, y: number): void {
    this.position = { x, y };
    this.update();
  }

  /** Moves the model point the note's line is attached to. */
  setPoint(point: readonly number[]): void {
    this.point = point;
    this.update();
  }

  /** Places the note and its line for the camera as it is now. */
  update(): void {
    if (this.closed) {
      return;
    }
    const at = this.host.screenPosition(this.point);
    const desired = this.position ?? { x: at.x + 40, y: at.y - 60 };
    const position = {
      x: Math.max(
        8,
        Math.min(desired.x, this.host.element.clientWidth - this.element.offsetWidth - 8),
      ),
      y: Math.max(
        8,
        Math.min(desired.y, this.host.element.clientHeight - this.element.offsetHeight - 8),
      ),
    };
    this.element.style.left = `${position.x}px`;
    this.element.style.top = `${position.y}px`;
    const [line, dot] = [...this.line.children] as [SVGLineElement, SVGCircleElement];
    line.setAttribute('x1', String(at.x));
    line.setAttribute('y1', String(at.y));
    line.setAttribute('x2', String(position.x));
    line.setAttribute('y2', String(position.y + 12));
    dot.setAttribute('cx', String(at.x));
    dot.setAttribute('cy', String(at.y));
    this.line.style.display = at.visible ? '' : 'none';
  }

  dispose(): void {
    if (this.closed) {
      return;
    }
    this.closed = true;
    this.off();
    this.element.remove();
    this.line.remove();
  }

  get disposed(): boolean {
    return this.closed;
  }

  private drag(bar: HTMLElement): void {
    bar.addEventListener('pointerdown', (down) => {
      if ((down.target as HTMLElement).closest('button')) {
        return;
      }
      const start = { x: this.element.offsetLeft, y: this.element.offsetTop };
      const move = (event: PointerEvent) =>
        this.setPosition(
          start.x + event.clientX - down.clientX,
          start.y + event.clientY - down.clientY,
        );
      const up = () => {
        window.removeEventListener('pointermove', move);
        window.removeEventListener('pointerup', up);
      };
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', up);
    });
  }
}
