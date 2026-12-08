// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  recordedSystemVariables,
  type SystemScopeLimit,
  type SystemScopeSeries,
  type SystemScopeView,
  type SystemTrace,
  sampleSystem,
  systemTimeRange,
  systemUnit,
  traceSystem,
} from './system.ts';
import {
  button,
  followTheme,
  formatTime,
  formatValue,
  make,
  type SystemSource,
  type SystemTheme,
  seriesColour,
  shadowHost,
  systemClock,
  systemColours,
  unitFactor,
  unitKind,
} from './system-ui.ts';

export type SystemScopesOptions = {
  /** The scopes to show; by default the recording's `views.scopes`, else its first recorded variables. */
  scopes?: SystemScopeView[];
  /** Plot height in CSS px; 150 by default. */
  height?: number;
  /** Show the probe scope, which plots the wires chosen with `probe`; true by default. */
  probe?: boolean;
  /** The most variables the probe scope plots at once; 4 by default. */
  maxProbes?: number;
  /** `light`, `dark`, or `auto` (the default) to follow the page. */
  theme?: SystemTheme;
};

export type SystemScopes = {
  element: HTMLElement;
  /** Shows these scopes in place of the default ones; `null` shows the default ones again. */
  show(scopes: SystemScopeView[] | null): void;
  /** Adds a variable to the probe scope, or removes it if it is there. */
  probe(variable: string): void;
  /** The variables in the probe scope. */
  readonly probes: string[];
  /** The time span shown, in s. */
  readonly range: [number, number];
  setRange(from: number, to: number): void;
  /** Shows the whole recording. */
  fit(): void;
  /** Changes the theme option. */
  setTheme(theme: SystemTheme): void;
  dispose(): void;
};

type Scope = {
  view: SystemScopeView;
  series: SystemScopeSeries[];
  limits: SystemScopeLimit[];
  probe: boolean;
  root: HTMLElement;
  canvas: HTMLCanvasElement;
  cursor: HTMLElement;
  axisUnit: string;
  cache: { key: string; traces: (SystemTrace | null)[] } | null;
};

/** A scope's series: `series`, else one per entry of `variables`. */
export function scopeSeries(view: SystemScopeView): SystemScopeSeries[] {
  return view.series ?? (view.variables ?? []).map((variable) => ({ variable }));
}

/**
 * The probe scope's rows: the probed variables grouped by the kind of their units, so that
 * each row has one axis (mm and m share one; mm and N do not).
 */
export function probeScopes(
  variables: readonly string[],
  unitOf: (variable: string) => string,
): SystemScopeView[] {
  const groups = new Map<string, string[]>();
  for (const variable of variables) {
    const kind = unitKind(unitOf(variable));
    groups.set(kind, [...(groups.get(kind) ?? []), variable]);
  }
  if (groups.size <= 1) return [{ title: 'Probe', variables: [...variables], unit: null }];
  return [...groups.values()].map((list) => {
    const unit = unitOf(list[0]);
    return { title: `Probe (${unit || 'no unit'})`, variables: list, unit: unit || null };
  });
}

/** Converts a recorded series to its axis unit, rejecting incompatible units. */
export function scopeUnitFactor(variable: string, unit: string, axisUnit: string): number {
  const factor = unitFactor(unit, axisUnit);
  if (factor === null)
    throw new Error(`Scope variable ${variable}: cannot convert ${unit} to ${axisUnit}`);
  return factor;
}

/** Nice tick values over `[min, max]`, about `count` of them. */
export function scopeTicks(min: number, max: number, count: number): number[] {
  const span = max - min;
  if (!(span > 0) || !Number.isFinite(span)) return [min];
  const raw = span / Math.max(1, count);
  const power = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw / 1.5) ?? 10 * power;
  const ticks: number[] = [];
  for (let k = Math.ceil(min / step - 1e-9); k * step <= max + step * 1e-9; k++)
    ticks.push(k === 0 ? 0 : Number((k * step).toPrecision(12)));
  return ticks;
}

/**
 * Plots recorded variables against time on canvases: the min/max band of each pixel column, the
 * value line, and a cursor at the playback time. Wheel or pinch zooms in time, dragging pans,
 * clicking seeks, double-clicking shows the whole recording.
 */
export function createSystemScopes(
  container: HTMLElement,
  source: SystemSource,
  options: SystemScopesOptions = {},
): SystemScopes {
  const clock = systemClock(source);
  const recording = clock.recording;
  const height = options.height ?? 150;
  const maxProbes = options.maxProbes ?? 4;
  const [start, end] = systemTimeRange(recording);
  let range: [number, number] = [start, end > start ? end : start + 1];
  const recorded = new Set(recordedSystemVariables(recording));
  const defaults = (): SystemScopeView[] => {
    if (options.scopes) return options.scopes;
    if (recording.views.scopes.length) return recording.views.scopes;
    return recordedSystemVariables(recording)
      .slice(0, 3)
      .map((id) => ({ title: id, variables: [id], series: [{ variable: id }], unit: null }));
  };
  const validateViews = (next: SystemScopeView[]) => {
    for (const view of next) {
      const series = scopeSeries(view);
      const axisUnit = view.unit ?? (series[0] ? systemUnit(recording, series[0].variable) : '');
      for (const entry of series) {
        if (recorded.has(entry.variable))
          scopeUnitFactor(entry.variable, systemUnit(recording, entry.variable), axisUnit);
      }
    }
  };
  let views = defaults();
  validateViews(views);
  let probes: string[] = [];
  const { element, root } = shadowHost(`
    .tools { margin-left:auto; display:flex; gap:6px; }
    .scope { border-top:1px solid var(--line); }
    .scope:first-of-type { border-top:0; }
    .label { display:flex; flex-wrap:wrap; align-items:baseline; gap:4px 12px; padding:6px 10px 2px; }
    .label b { font-weight:600; }
    .series { display:inline-flex; align-items:baseline; gap:5px; white-space:nowrap; }
    .swatch { width:12px; height:0; border-top:3px solid var(--colour); display:inline-block; transform:translateY(-3px); }
    .swatch.dashed { border-top-style:dashed; }
    .limit .swatch { --colour:var(--limit); border-top-width:2px; }
    .plot { position:relative; }
    .cursor { position:absolute; top:8px; bottom:20px; width:1px; background:var(--cursor); opacity:0.75; pointer-events:none; }
    .inspection { position:absolute; top:8px; right:8px; max-width:calc(100% - 66px); padding:6px 8px; background:var(--bg); border:1px solid var(--line); white-space:pre-line; pointer-events:none; }
    canvas { display:block; width:100%; touch-action:none; cursor:crosshair; }
    .hint { padding:0 10px 8px; }
  `);
  const frame = make('div', root, '', 'frame');
  const head = make('div', frame, '', 'head');
  make('h2', head, 'Scopes');
  const span = make('output', head, '', 'muted');
  span.id = 'range';
  const tools = make('div', head, '', 'tools');
  const zoom = (factor: number, at = (range[0] + range[1]) / 2) => {
    const width = Math.min((range[1] - range[0]) * factor, Math.max(end - start, 1e-9) * 4);
    const fraction = (at - range[0]) / (range[1] - range[0] || 1);
    setRange(at - fraction * width, at + (1 - fraction) * width);
  };
  button('−', tools, () => zoom(2)).setAttribute('aria-label', 'Zoom out in time');
  button('+', tools, () => zoom(0.5)).setAttribute('aria-label', 'Zoom in in time');
  button('Fit', tools, () => fit()).setAttribute('aria-label', 'Show the whole recording');
  const list = make('div', frame);
  list.id = 'scopes';
  let scopes: Scope[] = [];
  const palette = systemColours(root);
  let paletteVersion = 0;

  const build = () => {
    list.replaceChildren();
    const all: { view: SystemScopeView; probe: boolean }[] = views.map((view) => ({
      view,
      probe: false,
    }));
    if (options.probe !== false)
      all.push(
        ...probeScopes(probes, (v) => systemUnit(recording, v)).map((view) => ({
          view,
          probe: true,
        })),
      );
    scopes = all.map(({ view, probe }) => {
      const series = scopeSeries(view);
      const scopeRoot = make('div', list, '', 'scope');
      scopeRoot.dataset.title = view.title;
      if (probe) scopeRoot.dataset.probe = 'true';
      const label = make('div', scopeRoot, '', 'label');
      make('b', label, view.title);
      const axisUnit = view.unit ?? (series[0] ? systemUnit(recording, series[0].variable) : '');
      if (axisUnit) make('span', label, axisUnit, 'muted');
      series.forEach((entry, i) => {
        const item = make('span', label, '', 'series');
        item.dataset.variable = entry.variable;
        const swatch = make('span', item, '', 'swatch');
        swatch.style.setProperty('--colour', entry.colour ?? seriesColour(i));
        if (entry.style === 'dashed') swatch.classList.add('dashed');
        const name = make('span', item, entry.label ?? entry.variable);
        if (entry.label) name.title = entry.variable;
        if (!recorded.has(entry.variable)) make('span', item, 'not recorded', 'muted');
      });
      const limits = view.limits ?? [];
      for (const limit of limits) {
        const item = make('span', label, '', 'series limit');
        make('span', item, '', 'swatch dashed');
        make('span', item, `${limit.label ?? 'limit'} ${formatValue(limit.value, axisUnit)}`);
      }
      const plot = make('div', scopeRoot, '', 'plot');
      const canvas = make('canvas', plot);
      const cursor = make('div', plot, '', 'cursor');
      cursor.hidden = true;
      const inspection = make('div', plot, '', 'inspection');
      inspection.setAttribute('role', 'tooltip');
      inspection.hidden = true;
      canvas.style.height = `${height}px`;
      canvas.setAttribute('role', 'img');
      canvas.setAttribute(
        'aria-label',
        `${view.title}: ${series.map((e) => e.label ?? e.variable).join(', ') || 'nothing'} against time. Click to seek.`,
      );
      attach(canvas, series, axisUnit, inspection);
      if (probe && !series.length)
        make('div', scopeRoot, 'Click a wire in the diagram to plot it here.', 'muted hint');
      return {
        view,
        series,
        limits,
        probe,
        root: scopeRoot,
        canvas,
        cursor,
        axisUnit,
        cache: null,
      };
    });
    draw();
  };

  const left = 58;
  const right = 8;
  const top = 8;
  const bottom = 20;
  const draw = () => {
    const time = clock.time();
    const widths = scopes.map(({ canvas }) => canvas.clientWidth || 600);
    const label = `${formatTime(range[0])} – ${formatTime(range[1])}`;
    if (span.textContent !== label) span.textContent = label;
    const token = (name: string) => palette.resolve(`var(--${name})`);
    const colours = {
      muted: token('muted'),
      grid: token('grid'),
      event: token('event'),
      limit: token('limit'),
    };
    for (const [index, scope] of scopes.entries()) {
      const { canvas, series, cursor } = scope;
      const ratio = globalThis.devicePixelRatio || 1;
      const cssWidth = widths[index];
      const width = Math.round(cssWidth * ratio);
      const pixels = Math.round(height * ratio);
      if (canvas.width !== width || canvas.height !== pixels) {
        canvas.width = width;
        canvas.height = pixels;
      }
      const context = canvas.getContext('2d');
      const plotWidth = Math.max(1, Math.round(cssWidth - left - right));
      const x = (t: number) => left + (plotWidth * (t - range[0])) / (range[1] - range[0]);
      cursor.hidden = time === null || time < range[0] || time > range[1];
      if (!cursor.hidden && time !== null)
        cursor.style.transform = `translateX(${Math.round(x(time))}px)`;
      const key = `${range[0]},${range[1]},${cssWidth},${ratio},${paletteVersion}`;
      if (!context || scope.cache?.key === key) continue;
      scope.cache = {
        key,
        traces: series.map((entry) =>
          traceSystem(recording, entry.variable, range[0], range[1], plotWidth),
        ),
      };
      const traces = scope.cache.traces;
      const factors = traces.map((trace, i) =>
        trace ? scopeUnitFactor(series[i].variable, trace.unit, scope.axisUnit) : 1,
      );
      context.setTransform(ratio, 0, 0, ratio, 0, 0);
      context.clearRect(0, 0, cssWidth, height);
      let min = Infinity;
      let max = -Infinity;
      traces.forEach((trace, i) => {
        if (!trace) return;
        for (let c = 0; c < trace.min.length; c++) {
          if (Number.isNaN(trace.min[c])) continue;
          min = Math.min(min, trace.min[c] * factors[i]);
          max = Math.max(max, trace.max[c] * factors[i]);
        }
      });
      for (const limit of scope.limits) {
        min = Math.min(min, limit.value);
        max = Math.max(max, limit.value);
      }
      if (!Number.isFinite(min)) {
        min = -1;
        max = 1;
      } else if (max - min < 1e-12 * Math.max(1, Math.abs(max))) {
        const pad = Math.abs(max) * 0.1 || 1;
        min -= pad;
        max += pad;
      } else {
        const pad = (max - min) * 0.06;
        min -= pad;
        max += pad;
      }
      const plotHeight = height - top - bottom;
      const y = (v: number) => top + plotHeight * (1 - (v - min) / (max - min));
      context.font = '11px system-ui';
      context.fillStyle = colours.muted;
      context.strokeStyle = colours.grid;
      context.lineWidth = 1;
      context.textAlign = 'right';
      context.textBaseline = 'middle';
      for (const tick of scopeTicks(min, max, Math.max(2, Math.floor(plotHeight / 32)))) {
        const py = Math.round(y(tick)) + 0.5;
        context.beginPath();
        context.moveTo(left, py);
        context.lineTo(left + plotWidth, py);
        context.stroke();
        context.fillText(formatValue(tick), left - 6, py);
      }
      context.textAlign = 'center';
      context.textBaseline = 'top';
      for (const tick of scopeTicks(range[0], range[1], Math.max(2, Math.floor(plotWidth / 90)))) {
        const px = Math.round(x(tick)) + 0.5;
        context.beginPath();
        context.moveTo(px, top);
        context.lineTo(px, top + plotHeight);
        context.stroke();
        context.fillText(`${formatValue(tick)} s`, px, top + plotHeight + 4);
      }
      context.save();
      context.beginPath();
      context.rect(left, top, plotWidth, plotHeight);
      context.clip();
      context.fillStyle = colours.event;
      for (const event of recording.recording.events) {
        if (event.time < range[0] || event.time > range[1]) continue;
        context.fillRect(Math.round(x(event.time)), top, 1, plotHeight);
      }
      traces.forEach((trace, i) => {
        if (!trace) return;
        const entry = series[i];
        const own = palette.resolve(seriesColour(i));
        const colour = entry.colour ? palette.resolve(entry.colour, own) : own;
        const factor = factors[i];
        context.globalAlpha = 0.28;
        context.fillStyle = colour;
        for (let c = 0; c < trace.min.length; c++) {
          if (Number.isNaN(trace.min[c])) continue;
          const y0 = y(trace.max[c] * factor);
          const y1 = y(trace.min[c] * factor);
          context.fillRect(left + c, y0, 1, Math.max(1, y1 - y0));
        }
        context.globalAlpha = 1;
        context.strokeStyle = colour;
        context.lineWidth = 1.5;
        context.setLineDash(entry.style === 'dashed' ? [6, 4] : []);
        context.beginPath();
        let pen = false;
        for (let c = 0; c < trace.value.length; c++) {
          const v = trace.value[c];
          if (Number.isNaN(v)) {
            pen = false;
            continue;
          }
          if (pen) context.lineTo(left + c + 0.5, y(v * factor));
          else context.moveTo(left + c + 0.5, y(v * factor));
          pen = true;
        }
        context.stroke();
        context.setLineDash([]);
      });
      if (scope.limits.length) {
        context.strokeStyle = colours.limit;
        context.fillStyle = colours.limit;
        context.lineWidth = 1.5;
        context.setLineDash([5, 4]);
        context.textAlign = 'right';
        context.textBaseline = 'bottom';
        for (const limit of scope.limits) {
          const py = Math.round(y(limit.value)) + 0.5;
          context.beginPath();
          context.moveTo(left, py);
          context.lineTo(left + plotWidth, py);
          context.stroke();
          if (!limit.label) continue;
          // Above the line, or below it when the line is near the top.
          const above = py - top > 14;
          context.textBaseline = above ? 'bottom' : 'top';
          context.fillText(limit.label, left + plotWidth - 4, above ? py - 2 : py + 3);
        }
        context.setLineDash([]);
      }
      context.restore();
    }
  };

  let queued = false;
  const schedule = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      if (element.isConnected) draw();
    });
  };

  const timeAt = (canvas: HTMLCanvasElement, clientX: number) => {
    const rect = canvas.getBoundingClientRect();
    const plotWidth = Math.max(1, rect.width - left - right);
    return range[0] + ((clientX - rect.left - left) / plotWidth) * (range[1] - range[0]);
  };
  function attach(
    canvas: HTMLCanvasElement,
    series: SystemScopeSeries[],
    axisUnit: string,
    inspection: HTMLElement,
  ) {
    const pointers = new Map<number, number>();
    let drag: { x: number; range: [number, number]; moved: boolean } | null = null;
    let pinch: { distance: number; range: [number, number]; at: number } | null = null;
    const inspect = (event: PointerEvent) => {
      const time = timeAt(canvas, event.clientX);
      inspection.hidden = time < range[0] || time > range[1];
      if (inspection.hidden) return;
      inspection.textContent = [
        formatTime(time),
        ...series.map((entry) => {
          const value = sampleSystem(recording, entry.variable, time);
          const unit = systemUnit(recording, entry.variable);
          const label =
            value === null
              ? 'not recorded'
              : formatValue(value * scopeUnitFactor(entry.variable, unit, axisUnit), axisUnit);
          return `${entry.label ?? entry.variable}: ${label}`;
        }),
      ].join('\n');
    };
    canvas.addEventListener('pointerleave', () => {
      inspection.hidden = true;
    });
    canvas.addEventListener(
      'wheel',
      (event) => {
        event.preventDefault();
        zoom(event.deltaY > 0 ? 1.25 : 0.8, timeAt(canvas, event.clientX));
      },
      { passive: false },
    );
    canvas.addEventListener('pointerdown', (event) => {
      inspection.hidden = true;
      canvas.setPointerCapture?.(event.pointerId);
      pointers.set(event.pointerId, event.clientX);
      if (pointers.size === 2) {
        const [a, b] = [...pointers.values()];
        pinch = {
          distance: Math.abs(a - b) || 1,
          range: [...range],
          at: timeAt(canvas, (a + b) / 2),
        };
        drag = null;
      } else drag = { x: event.clientX, range: [...range], moved: false };
    });
    canvas.addEventListener('pointermove', (event) => {
      if (!pointers.has(event.pointerId)) {
        inspect(event);
        return;
      }
      pointers.set(event.pointerId, event.clientX);
      if (pinch && pointers.size === 2) {
        const [a, b] = [...pointers.values()];
        const factor = pinch.distance / (Math.abs(a - b) || 1);
        const width = (pinch.range[1] - pinch.range[0]) * factor;
        const fraction = (pinch.at - pinch.range[0]) / (pinch.range[1] - pinch.range[0]);
        setRange(pinch.at - fraction * width, pinch.at + (1 - fraction) * width);
      } else if (drag) {
        const dx = event.clientX - drag.x;
        if (Math.abs(dx) > 3) drag.moved = true;
        if (!drag.moved) return;
        const rect = canvas.getBoundingClientRect();
        const shift =
          (dx / Math.max(1, rect.width - left - right)) * (drag.range[1] - drag.range[0]);
        setRange(drag.range[0] - shift, drag.range[1] - shift);
      }
    });
    const release = (event: PointerEvent) => {
      if (!pointers.delete(event.pointerId)) return;
      if (drag && !drag.moved && event.type === 'pointerup') {
        const time = timeAt(canvas, event.clientX);
        clock.seek(Math.max(start, Math.min(end, time)));
        inspect(event);
      }
      drag = null;
      if (pointers.size < 2) pinch = null;
    };
    canvas.addEventListener('pointerup', release);
    canvas.addEventListener('pointercancel', release);
    canvas.addEventListener('dblclick', () => fit());
  }

  function setRange(from: number, to: number) {
    if (!Number.isFinite(from) || !Number.isFinite(to) || !(to > from)) return;
    const minimum = Math.max(recording.recording.interval / 50, 1e-9);
    if (to - from < minimum) {
      const middle = (from + to) / 2;
      from = middle - minimum / 2;
      to = middle + minimum / 2;
    }
    range = [from, to];
    for (const inspection of list.querySelectorAll<HTMLElement>('.inspection'))
      inspection.hidden = true;
    schedule();
  }
  function fit() {
    setRange(start, end > start ? end : start + 1);
  }

  const unsubscribe = clock.subscribe(schedule);
  const observer =
    typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => schedule());
  observer?.observe(list);
  container.append(element);
  const theme = followTheme(element, options.theme, () => {
    palette.clear();
    paletteVersion += 1;
    schedule();
  });
  build();
  return {
    element,
    show(next) {
      const nextViews = next ?? defaults();
      validateViews(nextViews);
      views = nextViews;
      build();
    },
    probe(variable) {
      probes = probes.includes(variable)
        ? probes.filter((v) => v !== variable)
        : [...probes, variable].slice(-maxProbes);
      build();
    },
    get probes() {
      return [...probes];
    },
    get range(): [number, number] {
      return [...range];
    },
    setRange,
    fit,
    setTheme: (next) => theme.set(next),
    dispose() {
      unsubscribe();
      theme.stop();
      observer?.disconnect();
      element.remove();
    },
  };
}
