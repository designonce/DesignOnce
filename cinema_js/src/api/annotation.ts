// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A note over the view, or a drafting leader, joined by a line to a point of the model, which
// follows the camera.

import { invalid } from '../core/errors.ts';
import { hasReportTheme } from '../ui/theme.ts';
import { type LeaderBox, type LeaderPlace, layoutLeaders } from './leader-layout.ts';

export type AnnotationOptions = {
  /** The model point the note is about, in the model's frame. */
  point: readonly number[];
  /**
   * `'note'` (the default) is a box with a title bar, joined to the point by a line with a dot.
   * `'leader'` is a drafting leader: a line from the point at 45 degrees to a short horizontal
   * line, the shoulder, with `content` written on the shoulder. A leader has no box, title bar,
   * close button or background, takes no pointer events, and uses the page's font. It takes only
   * `point`, `content` (a string), `color` and `position`.
   */
  kind?: 'note' | 'leader';
  title?: string;
  /** Buttons for the title bar, before its close button. */
  headerActions?: HTMLElement;
  /** The note's widest, in pixels: 280 by default, and never wider than the view. */
  maxWidth?: number;
  /** Text, or an element the page made. A leader takes only text. */
  content: string | HTMLElement;
  /** The line's and the title bar's colour; for a leader, the line's and the text's colour. */
  color?: string;
  /**
   * The note's top-left corner in the view, in CSS pixels; by default to the right of the point.
   * For a leader, the start of the shoulder: by default 40 px right of the point and 40 px above
   * it. Without a position, the leader is placed with the other visible leaders in the view.
   * Its shoulder starts 40 px right and above the point when there is room, turns left at the
   * right edge, or goes below the point when there is no room above.
   */
  position?: { x: number; y: number };
  /** Whether the note has a close button. */
  closable?: boolean;
};

/** What an annotation needs from its viewer. */
export type AnnotationHost = {
  element: HTMLElement;
  /** One viewer owns the placement of its leaders, even when another viewer uses the same element. */
  owner?: object;
  onDispose?(annotation: Annotation): void;
  screenPosition(point: readonly number[]): { x: number; y: number; visible: boolean };
  onCamera(listener: () => void): () => void;
};

const SVG = 'http://www.w3.org/2000/svg';
/** The first run of an automatic leader's sloping line, in CSS pixels. */
export const LEADER_RUN = 40;
/** The space kept between a note or a leader's shoulder and the view's edge, in CSS pixels. */
const EDGE = 8;
/** The options a leader does not take. */
const NOT_FOR_LEADER = ['title', 'headerActions', 'closable', 'maxWidth'] as const;

type LeaderGroup = { leaders: Annotation[]; layingOut: boolean };
const leaderGroups = new WeakMap<object, LeaderGroup>();

export class Annotation {
  readonly element: HTMLElement;
  private readonly line: SVGSVGElement;
  private readonly off: () => void;
  private readonly host: AnnotationHost;
  private readonly kind: 'note' | 'leader';
  private readonly resize: ResizeObserver | undefined;
  private point: readonly number[];
  private position: { x: number; y: number } | undefined;
  private closed = false;
  private previousKey: string | undefined;

  constructor(host: AnnotationHost, options: AnnotationOptions) {
    this.kind = options.kind ?? 'note';
    if (this.kind === 'leader') {
      for (const key of NOT_FOR_LEADER) {
        if (options[key] !== undefined) {
          throw invalid(
            `annotate.${key}`,
            'a leader takes only point, content, color and position',
          );
        }
      }
      if (typeof options.content !== 'string') {
        throw invalid('annotate.content', 'a leader needs a string');
      }
    } else if (this.kind !== 'note') {
      throw invalid('annotate.kind', "needs 'note' or 'leader'");
    }
    this.host = host;
    this.point = options.point;
    this.position = options.position;
    const themed = hasReportTheme(host.element);
    const color = options.color ?? (themed ? 'var(--annotation)' : '#3b6fd8');
    this.line = document.createElementNS(SVG, 'svg');
    this.line.setAttribute('class', 'cinema-annotation-line');
    this.line.style.cssText =
      'position:absolute;inset:0;width:100%;height:100%;pointer-events:none';
    if (this.kind === 'leader') {
      const path = document.createElementNS(SVG, 'polyline');
      // As style, as an attribute may not resolve the theme's `var()`.
      path.style.stroke = color;
      path.style.fill = 'none';
      path.setAttribute('stroke-width', '1.5');
      this.line.append(path);
      // The side padding makes the shoulder, which is as wide as this element, one character
      // longer than the text, half a character at each end.
      this.element = document.createElement('span');
      this.element.className = 'cinema-annotation-leader';
      this.element.style.cssText = `position:absolute;padding:0 0.5ch 2px;white-space:pre;line-height:1.2;color:${color};pointer-events:none;user-select:none`;
      this.element.textContent = options.content as string;
      host.element.append(this.line, this.element);
      // The text's width changes when a web font loads after the leader is drawn.
      this.resize =
        typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => this.update());
      this.resize?.observe(this.element);
      this.off = host.onCamera(() => this.update());
      let group = leaderGroups.get(host.owner ?? host);
      if (!group) {
        group = { leaders: [], layingOut: false };
        leaderGroups.set(host.owner ?? host, group);
      }
      group.leaders.push(this);
      this.update();
      return;
    }
    this.resize = undefined;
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

  /**
   * Moves the note's top-left corner, or the start of a leader's shoulder, to `x`, `y` in the
   * view.
   */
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
    if (this.kind === 'leader') {
      this.layoutGroup();
      return;
    }
    const at = this.host.screenPosition(this.point);
    const desired = this.position ?? { x: at.x + 40, y: at.y - 60 };
    const position = {
      x: Math.max(
        EDGE,
        Math.min(desired.x, this.host.element.clientWidth - this.element.offsetWidth - EDGE),
      ),
      y: Math.max(
        EDGE,
        Math.min(desired.y, this.host.element.clientHeight - this.element.offsetHeight - EDGE),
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
    this.host.onDispose?.(this);
    this.off();
    this.resize?.disconnect();
    this.element.remove();
    this.line.remove();
    if (this.kind === 'leader') {
      const group = leaderGroups.get(this.host.owner ?? this.host);
      if (group) {
        group.leaders = group.leaders.filter((leader) => leader !== this);
        if (group.leaders.length === 0) leaderGroups.delete(this.host.owner ?? this.host);
        else this.layoutGroup(group);
      }
    }
  }

  get disposed(): boolean {
    return this.closed;
  }

  /** Reposition this viewer's leaders using their current projected points and text sizes. */
  private layoutGroup(existing?: LeaderGroup): void {
    const group = existing ?? leaderGroups.get(this.host.owner ?? this.host);
    if (!group || group.layingOut) return;
    group.layingOut = true;
    try {
      const automatic: Array<{ leader: Annotation; at: { x: number; y: number } }> = [];
      const taken: LeaderBox[] = [];
      for (const leader of group.leaders) {
        const at = leader.host.screenPosition(leader.point);
        const display = at.visible ? '' : 'none';
        leader.line.style.display = display;
        leader.element.style.display = display;
        if (!at.visible) continue;
        if (leader.position) {
          const box = leader.placeLeader(at, leader.position);
          taken.push(box);
        } else {
          automatic.push({ leader, at });
        }
      }
      const places = layoutLeaders(
        automatic.map(({ leader, at }) => ({
          x: at.x,
          y: at.y,
          width: leader.element.offsetWidth,
          height: leader.element.offsetHeight,
          previous: leader.previousKey,
        })),
        {
          bounds: {
            x: EDGE,
            y: EDGE,
            width: Math.max(0, this.host.element.clientWidth - 2 * EDGE),
            height: Math.max(0, this.host.element.clientHeight - 2 * EDGE),
          },
          taken,
        },
      );
      for (let i = 0; i < automatic.length; i++) {
        const { leader, at } = automatic[i];
        const place = places[i];
        leader.previousKey = place.key;
        leader.drawLeader(at, place);
      }
    } finally {
      group.layingOut = false;
    }
  }

  /** Draw an explicitly positioned leader, with its existing shoulder direction. */
  private placeLeader(at: { x: number; y: number }, start: { x: number; y: number }): LeaderBox {
    const shoulder = this.element.offsetWidth;
    let right = start.x >= at.x;
    if (right && start.x + shoulder > this.host.element.clientWidth - EDGE) right = false;
    const box = {
      x: right ? start.x : start.x - shoulder,
      y: start.y - this.element.offsetHeight,
      width: shoulder,
      height: this.element.offsetHeight,
    };
    this.drawLeader(at, { ...start, right, box, key: '' });
    return box;
  }

  private drawLeader(at: { x: number; y: number }, place: LeaderPlace): void {
    const end = place.right ? place.x + place.box.width : place.x - place.box.width;
    const path = this.line.firstElementChild as SVGPolylineElement;
    path.setAttribute('points', `${at.x},${at.y} ${place.x},${place.y} ${end},${place.y}`);
    this.element.style.left = `${place.box.x}px`;
    this.element.style.top = `${place.box.y}px`;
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
