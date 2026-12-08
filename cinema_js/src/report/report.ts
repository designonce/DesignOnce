// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A report page's 3D walkthrough and side-by-side pair, drawn with Cinema JS from transfer files.
// Coordinates are CAD millimetres, Z up.

import type { Instance, Model } from '../api/model.ts';
import { createViewer, type Viewer } from '../api/viewer.ts';
import { parseColor } from '../core/color.ts';
import { CSS_COLORS } from '../core/css-colors.ts';
import { look } from '../core/look.ts';
import type { Shape } from '../core/shapes.ts';

type Point = [number, number, number];
/** `[tag, regex on the part name, optional (centre, name) => boolean]`. */
type TagRule = [string, string, ((centre: Point, name: string) => boolean)?];
type OverlaySpec =
  | { type: 'box'; min: Point; max: Point; colour?: number | string; opacity?: number }
  | { type: 'line'; a: Point; b: Point; colour?: number | string }
  | { type: 'tube'; pts: Point[]; r?: number; colour?: number | string; opacity?: number };
export type PartInfo = { name: string; tags: Set<string>; centre: Point };

export type ReportStep = {
  title: string;
  kicker?: string;
  /** Trusted HTML, the author's own copy. */
  text?: string;
  /** The direction from the target to the camera. */
  view: Point;
  target: Point;
  dist: number;
  focus?: string[] | 'all';
  hide?: string[];
  ghost?: string[];
  ghostWhen?: (info: PartInfo) => boolean;
  overlays?: string[];
  /** `[point, text, class?]`; the class `risk` marks a risk. */
  pins?: Array<[Point, string, string?]>;
  /** `[from, to, text]`. */
  dims?: Array<[Point, Point, string]>;
  /** Faces to light, by part name and face ids such as `Face(3v1)`. */
  faces?: Array<{ part: string; ids: string[]; colour?: string }>;
};

export type ReportConfig = {
  model?: string;
  ghostModel?: string;
  ghostPrefix?: string;
  ghostColour?: number | string;
  storageKey?: string;
  contextGroup?: string;
  fallback?: { tour?: string };
  tags?: TagRule[];
  explode?: Record<string, Point>;
  overlays?: Record<string, OverlaySpec[]>;
  steps?: ReportStep[];
  pair?: Array<{ model: string; fallback?: string }>;
  pairViews?: Record<string, { view: Point; target: Point; dist: number }>;
};

/** An orthographic camera's height that frames what a 30° perspective camera at `dist` shows. */
const heightAt = (dist: number) => 2 * dist * Math.tan(Math.PI / 12);
const colour = (c: number | string | undefined, fallback: number) =>
  parseColor(c ?? fallback, 'report colour', CSS_COLORS);

function aim(viewer: Viewer, view: Point, target: Point, dist: number): void {
  const length = Math.hypot(...view) || 1;
  viewer.camera.set({
    position: target.map((t, i) => t + (view[i] / length) * dist) as Point,
    target,
    up: [0, 0, 1],
    height: heightAt(dist),
  });
}

function fallbackImage(
  host: HTMLElement | null,
  status: HTMLElement | null,
  src?: string,
  message?: string,
) {
  if (!host) return;
  if (src) {
    const image = document.createElement('img');
    image.className = 'fallback';
    image.src = src;
    image.alt = 'Fixed view of the assembly';
    host.append(image);
  }
  if (status && message) status.textContent = message;
}

/** The instances of a model, each with its tags and middle. */
export function classify(
  model: Model,
  config: ReportConfig,
): Array<{ instance: Instance; info: PartInfo }> {
  return model.children
    .filter((n): n is Instance => typeof (n as Instance).faces === 'function')
    .map((instance) => {
      const name = instance.name;
      const centre = instance.centre() ?? [0, 0, 0];
      const tags = new Set<string>();
      if (instance.group === (config.contextGroup ?? 'context')) tags.add('context');
      for (const [tag, pattern, when] of config.tags ?? []) {
        if (new RegExp(pattern).test(name) && (!when || when(centre, name))) tags.add(tag);
      }
      if (tags.size === 0) tags.add('hardware');
      return { instance, info: { name, tags, centre } };
    });
}

export const matches = (info: PartInfo, list: string[] | 'all' | undefined) =>
  list === 'all' || (list ?? []).some((t) => info.tags.has(t));

function overlay(specs: OverlaySpec[]): Shape[] {
  return specs.map((s): Shape => {
    if (s.type === 'box')
      return {
        type: 'box',
        min: s.min,
        max: s.max,
        style: { color: colour(s.colour, 0x16a085), opacity: s.opacity, lit: true },
      };
    if (s.type === 'line')
      return { type: 'line', points: [s.a, s.b], style: { color: colour(s.colour, 0x1f6fb2) } };
    return {
      type: 'tube',
      points: s.pts,
      radius: s.r ?? 2,
      style: { color: colour(s.colour, 0x16a085), opacity: s.opacity, lit: true },
    };
  });
}

/** The report's viewers, for a page that drives them further. */
export type Report = {
  tour?: Viewer;
  pair: Viewer[];
  step(index: number): void;
  ready: Promise<void>;
  /** The walkthrough's model and its ghost model, once `ready` has resolved. */
  model?: Model;
  ghostModel?: Model;
};

/**
 * Builds the walkthrough in `#tour-stage` and the pair in `#viewer-1` and `#viewer-2`, with the
 * report markup from `config` (`window.REPORT_VIEWER` by default).
 */
export function report(
  config: ReportConfig = (globalThis as { REPORT_VIEWER?: ReportConfig }).REPORT_VIEWER ?? {},
): Report {
  const $ = (id: string) => document.getElementById(id);
  const reduced = globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false;
  const make = (host: HTMLElement) => {
    try {
      return createViewer(host, {
        kernel: 'worker',
        motionSmoothing: reduced ? 'none' : 'light',
      });
    } catch {
      return undefined;
    }
  };

  // The side-by-side pair: linked cameras, see-through context parts.
  const pair: Viewer[] = [];
  const pairContext: Instance[] = [];
  (config.pair ?? []).forEach((p, i) => {
    const host = $(`viewer-${i + 1}`);
    const status = $(`status-${i + 1}`);
    if (!host) return;
    const viewer = make(host);
    if (!viewer) {
      fallbackImage(host, status, p.fallback, 'WebGL unavailable; fixed view shown');
      return;
    }
    for (const other of pair) viewer.link(other);
    pair.push(viewer);
    viewer
      .load(p.model)
      .then((model) => {
        for (const { instance, info } of classify(model, config)) {
          if (info.tags.has('context')) {
            instance.style({ opacity: 0.45 });
            pairContext.push(instance);
          }
        }
        if (status) status.textContent = '';
      })
      .catch(() => fallbackImage(host, status, p.fallback, 'Model did not load; fixed view shown'));
  });
  const aimPair = (name: string) => {
    const view = config.pairViews?.[name];
    if (!view) return;
    for (const viewer of pair) aim(viewer, view.view, view.target, view.dist);
    document.querySelectorAll<HTMLElement>('[data-pair-view]').forEach((b) => {
      b.setAttribute('aria-pressed', String(b.dataset.pairView === name));
    });
  };
  if (pair.length && config.pairViews) {
    aimPair(Object.keys(config.pairViews)[0]);
    document.querySelectorAll<HTMLElement>('[data-pair-view]').forEach((b) => {
      b.addEventListener('click', () => aimPair(b.dataset.pairView ?? ''));
    });
    const toggle = $('pair-context');
    toggle?.addEventListener('click', () => {
      const on = toggle.getAttribute('aria-pressed') !== 'true';
      toggle.setAttribute('aria-pressed', String(on));
      for (const instance of pairContext) instance.style({ visible: on });
    });
  }

  // The walkthrough.
  const host = $('tour-stage');
  const steps = config.steps ?? [];
  const tour = host && steps.length ? make(host) : undefined;
  if (host && steps.length && !tour) {
    fallbackImage(
      host,
      $('tour-status'),
      config.fallback?.tour,
      'WebGL unavailable; fixed view shown',
    );
  }
  const state = {
    step: 0,
    ghostOn: true,
    contextOn: true,
    labelsOn: true,
    explode: 0,
    parts: [] as Array<{ instance: Instance; info: PartInfo }>,
    ghosts: [] as Array<{ instance: Instance; info: PartInfo }>,
    overlays: {} as Record<string, Shape[]>,
    pins: [] as Array<{ element: HTMLElement; at: Point }>,
    lit: [] as Array<{ style(o: Record<string, unknown> | null): unknown }>,
  };
  const storageKey = config.storageKey ?? 'report-tour-step';

  const placePins = () => {
    if (!tour) return;
    for (const pin of state.pins) {
      const at = tour.screenPosition(pin.at);
      pin.element.hidden = !at.visible || !state.labelsOn;
      pin.element.style.left = `${at.x}px`;
      pin.element.style.top = `${at.y}px`;
    }
  };
  const caption = (i: number) => {
    const s = steps[i];
    const box = $('tour-caption');
    if (box) {
      box.innerHTML = `<div class="eyebrow">Step ${i + 1} of ${steps.length}${s.kicker ? ` · ${s.kicker}` : ''}</div><h3>${s.title}</h3>${s.text ?? ''}`;
    }
  };
  const applyExplode = () => {
    for (const { instance, info } of state.parts) {
      const entry = Object.entries(config.explode ?? {}).find(([tag]) => info.tags.has(tag));
      instance.style({
        position: entry ? (entry[1].map((v) => v * state.explode) as Point) : [0, 0, 0],
      });
    }
  };
  const applyStep = (i: number) => {
    if (!tour) return;
    const step = steps[i];
    state.step = i;
    for (const { instance, info } of state.parts) {
      const context = info.tags.has('context');
      const focus = matches(info, step.focus);
      instance.style({
        visible: !matches(info, step.hide) && !(context && !state.contextOn),
        opacity: focus && !context ? 1 : focus || step.focus === 'all' ? 0.5 : look.faintOpacity,
      });
    }
    for (const { instance, info } of state.ghosts) {
      instance.style({
        visible:
          state.ghostOn && matches(info, step.ghost) && (!step.ghostWhen || step.ghostWhen(info)),
      });
    }
    for (const lit of state.lit) lit.style(null);
    state.lit = [];
    for (const face of step.faces ?? []) {
      const part = state.parts.find((p) => p.info.name === face.part);
      if (part && face.ids.length > 0) {
        // The part is drawn faint and its step faces solid, seen from either side, as `render`
        // draws a part with highlighted faces, so faces inside it show.
        part.instance.style({ opacity: look.faintOpacity });
        const selection = part.instance.faces(face.ids);
        selection.style({ color: face.colour ?? '#1f6fb2', opacity: 1, side: 'double' });
        state.lit.push(selection);
      }
    }
    for (const [key, shapes] of Object.entries(state.overlays))
      tour.setOverlay(key, (step.overlays ?? []).includes(key) ? shapes : null);
    tour.setOverlay(
      'dimensions',
      (step.dims ?? []).map(
        ([a, b]): Shape => ({ type: 'dimension', a, b, style: { color: '#222222' } }),
      ),
    );
    for (const pin of state.pins) pin.element.remove();
    state.pins = [];
    const pin = (at: Point, text: string, className?: string) => {
      const element = document.createElement('div');
      element.className = `pin${className ? ` ${className}` : ''}`;
      element.textContent = text;
      host?.append(element);
      state.pins.push({ element, at });
    };
    for (const [at, text, className] of step.pins ?? []) pin(at, text, className);
    for (const [a, b, text] of step.dims ?? [])
      pin(a.map((v, k) => (v + b[k]) / 2) as Point, text, 'dim');
    aim(tour, step.view, step.target, step.dist);
    tour.redraw();
    placePins();
    caption(i);
    document.querySelectorAll('#tour-steps button').forEach((b, k) => {
      if (k === i) b.setAttribute('aria-current', 'step');
      else b.removeAttribute('aria-current');
    });
    const prev = $('tour-prev') as HTMLButtonElement | null;
    const next = $('tour-next') as HTMLButtonElement | null;
    if (prev) prev.disabled = i === 0;
    if (next) next.disabled = i === steps.length - 1;
    try {
      localStorage.setItem(storageKey, String(i));
    } catch {}
  };

  let first = 0;
  try {
    const saved = Number(localStorage.getItem(storageKey));
    if (saved >= 0 && saved < steps.length) first = saved;
  } catch {}
  let ready = Promise.resolve();
  const page: Report = { tour, pair, step: (i) => applyStep(i), ready };
  if (host && steps.length) {
    steps.forEach((s, i) => {
      const item = document.createElement('li');
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'btn';
      b.textContent = String(i + 1);
      b.title = s.title;
      b.setAttribute('aria-label', `Step ${i + 1}: ${s.title}`);
      b.addEventListener('click', () => state.parts.length && applyStep(i));
      item.append(b);
      $('tour-steps')?.append(item);
    });
    const go = (d: number) => {
      if (!state.parts.length) return;
      const n = Math.max(0, Math.min(steps.length - 1, state.step + d));
      if (n !== state.step) applyStep(n);
    };
    $('tour-prev')?.addEventListener('click', () => go(-1));
    $('tour-next')?.addEventListener('click', () => go(1));
    host.tabIndex = 0;
    host.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowRight') go(1);
      if (e.key === 'ArrowLeft') go(-1);
    });
    const toggle = (id: string, key: 'ghostOn' | 'contextOn' | 'labelsOn', after?: () => void) => {
      const el = $(id);
      el?.addEventListener('click', () => {
        state[key] = !state[key];
        el.setAttribute('aria-pressed', String(state[key]));
        after?.();
      });
    };
    toggle('t-ghost', 'ghostOn', () => applyStep(state.step));
    toggle('t-context', 'contextOn', () => applyStep(state.step));
    toggle('t-labels', 'labelsOn', placePins);
    const spin = $('t-spin');
    spin?.addEventListener('click', () => {
      const on = spin.getAttribute('aria-pressed') !== 'true';
      spin.setAttribute('aria-pressed', String(on));
      tour?.set({ spin: on });
    });
    const explode = $('t-explode') as HTMLInputElement | null;
    explode?.addEventListener('input', () => {
      state.explode = Number(explode.value);
      applyExplode();
    });
    caption(first);
    if (tour) {
      tour.on('camerachange', placePins);
      const tip = document.createElement('div');
      tip.className = 'hover-tip';
      tip.hidden = true;
      host.append(tip);
      tour.on('hover', (event) => {
        const hit = (event.hits as Array<{ instance: string; model: string }> | undefined)?.[0];
        tip.hidden = !hit;
        if (!hit) return;
        const ghost = state.ghosts.find(
          (g) => g.instance.path === hit.instance && g.instance.model.name === hit.model,
        );
        const part =
          ghost ??
          state.parts.find(
            (p) => p.instance.path === hit.instance && p.instance.model.name === hit.model,
          );
        tip.textContent = `${ghost ? (config.ghostPrefix ?? 'Before: ') : ''}${part?.info.name ?? ''}`;
      });
      host.addEventListener('pointermove', (e) => {
        const rect = host.getBoundingClientRect();
        tip.style.left = `${e.clientX - rect.left}px`;
        tip.style.top = `${e.clientY - rect.top}px`;
      });
      const viewer = tour;
      ready = (async () => {
        try {
          const after = await viewer.load(config.model ?? '');
          page.model = after;
          state.parts = classify(after, config);
          if (config.ghostModel) {
            const before = await viewer.load(config.ghostModel);
            page.ghostModel = before;
            state.ghosts = classify(before, config).filter((g) => !g.info.tags.has('context'));
            for (const { instance } of classify(before, config)) {
              instance.style({
                color: colour(config.ghostColour, 0xd64541),
                opacity: look.faintOpacity,
                visible: false,
                pickable: true,
              });
            }
          }
          for (const [key, spec] of Object.entries(config.overlays ?? {}))
            state.overlays[key] = overlay(spec);
          const status = $('tour-status');
          if (status) status.textContent = '';
          applyStep(first);
        } catch {
          fallbackImage(
            host,
            $('tour-status'),
            config.fallback?.tour,
            'Model did not load; fixed view shown',
          );
        }
      })();
    }
  }
  page.ready = ready;
  return page;
}
