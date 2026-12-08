// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The event log and the measures table of a system recording.

import type {
  SystemEventAction,
  SystemMeasureView,
  SystemMonitorResult,
  SystemRecording,
} from './system.ts';
import {
  button,
  followTheme,
  formatTime,
  formatValue,
  make,
  type SystemSource,
  type SystemTheme,
  shadowHost,
  systemClock,
} from './system-ui.ts';

export type SystemPanel = {
  element: HTMLElement;
  /** Changes the theme option. */
  setTheme(theme: SystemTheme): void;
  dispose(): void;
};

/** One action as a short sentence. */
export function describeSystemAction(action: SystemEventAction): string {
  const parts: string[] = [action.action.replaceAll('_', ' ')];
  if (action.target) parts.push(action.target);
  if (action.value !== undefined) parts.push(`= ${formatValue(action.value)}`);
  if (action.message) parts.push(`“${action.message}”`);
  if (action.queued_for !== undefined)
    parts.push(
      `(queued for ${formatTime(action.queued_for)}${action.queued_as ? ` as ${action.queued_as}` : ''})`,
    );
  return parts.join(' ');
}

export type SystemEventsOptions = {
  /** Panel title; "Events" by default. */
  title?: string;
  /** `light`, `dark`, or `auto` (the default) to follow the page. */
  theme?: SystemTheme;
};

/**
 * The recorded events, in time order, with their actions. Clicking an event seeks to it; events
 * before the playback time are marked as past and the latest of them as current.
 */
export function createSystemEvents(
  container: HTMLElement,
  source: SystemSource,
  options: SystemEventsOptions = {},
): SystemPanel {
  const clock = systemClock(source);
  const events = clock.recording.recording.events
    .map((event, i) => ({ event, i }))
    .sort((a, b) => a.event.time - b.event.time || a.i - b.i)
    .map(({ event }) => event);
  const { element, root } = shadowHost(`
    tr.past td { opacity:.7; }
    tr[aria-current=true] { background:var(--accent-soft); }
    tr[aria-current=true] td { opacity:1; }
    td button { border:0; padding:0; color:var(--accent); font-variant-numeric:tabular-nums; white-space:nowrap; }
    .scroll { max-height:var(--system-events-height,260px); }
    input { width:min(220px,100%); }
  `);
  const frame = make('div', root, '', 'frame');
  const head = make('div', frame, '', 'head');
  make('h2', head, options.title ?? 'Events');
  make('span', head, `${events.length}`, 'muted');
  const filter = make('input', head);
  filter.type = 'search';
  filter.placeholder = 'Filter';
  filter.setAttribute('aria-label', 'Filter events');
  filter.style.marginLeft = 'auto';
  const scroll = make('div', frame, '', 'scroll');
  const table = make('table', scroll);
  table.id = 'events';
  const header = make('tr', make('thead', table));
  for (const label of ['Time', 'Event', 'Actions']) make('th', header, label);
  const body = make('tbody', table);
  const rows = events.map((event) => {
    const row = make('tr', body);
    row.dataset.time = String(event.time);
    row.dataset.event = event.id;
    button(formatTime(event.time), make('td', row), () => clock.seek(event.time)).setAttribute(
      'aria-label',
      `Seek to ${event.id} at ${formatTime(event.time)}`,
    );
    const name = make('td', row, event.id);
    if (event.scheduled_by) make('div', name, `after ${event.scheduled_by}`, 'muted');
    make('td', row, event.actions.map(describeSystemAction).join('; ') || '–');
    return { row, text: row.textContent?.toLowerCase() ?? '' };
  });
  if (!events.length) make('p', frame, 'No events recorded.', 'muted').style.padding = '0 10px';
  filter.oninput = () => {
    const query = filter.value.trim().toLowerCase();
    for (const { row, text } of rows) row.hidden = !!query && !text.includes(query);
  };
  const update = () => {
    const time = clock.time();
    let current = -1;
    events.forEach((event, i) => {
      const past = time !== null && event.time <= time + 1e-12;
      rows[i].row.classList.toggle('past', past);
      if (past) current = i;
    });
    rows.forEach(({ row }, i) => {
      row.setAttribute('aria-current', String(i === current));
    });
  };
  const unsubscribe = clock.subscribe(update);
  update();
  container.append(element);
  const theme = followTheme(element, options.theme);
  return {
    element,
    setTheme: (next) => theme.set(next),
    dispose() {
      unsubscribe();
      theme.stop();
      element.remove();
    },
  };
}

export type SystemMeasureRow = {
  label: string;
  monitor: string;
  result: SystemMonitorResult | null;
  limit: number | null;
  sense: 'max' | 'min' | null;
  /** How far the value is inside the limit, in the monitor's unit; negative when outside. */
  margin: number | null;
  pass: boolean | null;
};

/**
 * The rows of the measures table: `views.measures` if the recording has any, else every monitor.
 * A `max` limit passes when the value is at or below it; `min` when at or above. Without `sense`,
 * the monitor kind (`max`/`min`) decides.
 */
export function systemMeasureRows(recording: SystemRecording): SystemMeasureRow[] {
  const results = new Map(recording.monitors.map((m) => [m.id, m]));
  const views: SystemMeasureView[] = recording.views.measures.length
    ? recording.views.measures
    : recording.monitors.map((m) => ({ label: m.id, monitor: m.id, limit: null, sense: null }));
  return views.map((view) => {
    const result = results.get(view.monitor) ?? null;
    const sense =
      view.sense ?? (result?.kind === 'min' ? 'min' : result?.kind === 'max' ? 'max' : null);
    const value = result?.value ?? null;
    const margin =
      view.limit === null || value === null || sense === null
        ? null
        : sense === 'max'
          ? view.limit - value
          : value - view.limit;
    return {
      label: view.label,
      monitor: view.monitor,
      result,
      limit: view.limit,
      sense,
      margin,
      pass: margin === null ? null : margin >= 0,
    };
  });
}

export type SystemMeasuresOptions = {
  /** Panel title; "Measures" by default. */
  title?: string;
  /** `light`, `dark`, or `auto` (the default) to follow the page. */
  theme?: SystemTheme;
};

/**
 * The monitors' results: value, when it was taken (click to seek), limit, margin and whether it
 * passes. Monitors of an incomplete run are marked partial.
 */
export function createSystemMeasures(
  container: HTMLElement,
  source: SystemSource,
  options: SystemMeasuresOptions = {},
): SystemPanel {
  const clock = systemClock(source);
  const rows = systemMeasureRows(clock.recording);
  const { element, root } = shadowHost(`
    td button { border:0; padding:0; color:var(--accent); font-variant-numeric:tabular-nums; white-space:nowrap; }
  `);
  const frame = make('div', root, '', 'frame');
  const head = make('div', frame, '', 'head');
  make('h2', head, options.title ?? 'Measures');
  if (!clock.recording.recording.complete) make('span', head, 'run incomplete', 'muted partial');
  const scroll = make('div', frame, '', 'scroll');
  const table = make('table', scroll);
  table.id = 'measures';
  const header = make('tr', make('thead', table));
  for (const label of ['Measure', 'Value', 'At', 'Limit', 'Margin', 'Result'])
    make('th', header, label);
  const body = make('tbody', table);
  for (const row of rows) {
    const tr = make('tr', body);
    tr.dataset.monitor = row.monitor;
    const name = make('td', tr, row.label);
    if (row.label !== row.monitor) make('div', name, row.monitor, 'muted');
    const unit = row.result?.unit ?? '';
    const times = row.result?.times ?? [];
    make(
      'td',
      tr,
      row.result
        ? row.result.kind === 'crossings'
          ? `${times.length} crossing${times.length === 1 ? '' : 's'}`
          : formatValue(row.result.value, unit)
        : 'not exported',
      'num',
    );
    const at = make('td', tr, '', 'num');
    const when = row.result?.time ?? times[0] ?? null;
    if (when !== null)
      button(formatTime(when), at, () => clock.seek(when)).setAttribute(
        'aria-label',
        `Seek to ${row.label} at ${formatTime(when)}`,
      );
    else at.textContent = '–';
    make(
      'td',
      tr,
      row.limit === null
        ? '–'
        : `${row.sense === 'min' ? '≥' : '≤'} ${formatValue(row.limit, unit)}`,
      'num',
    );
    const margin =
      row.margin === null
        ? '–'
        : `${formatValue(row.margin, unit)}${row.limit ? ` (${formatValue((100 * row.margin) / Math.abs(row.limit))} %)` : ''}`;
    make('td', tr, margin, 'num');
    const partial = row.result && !row.result.complete;
    make(
      'td',
      tr,
      row.pass === null ? '–' : `${row.pass ? 'Pass' : 'Fail'}${partial ? ' (partial)' : ''}`,
      row.pass === null ? 'muted' : row.pass ? 'pass' : 'fail',
    );
  }
  if (!rows.length) make('p', frame, 'No monitors recorded.', 'muted').style.padding = '0 10px';
  container.append(element);
  const theme = followTheme(element, options.theme);
  return {
    element,
    setTheme: (next) => theme.set(next),
    dispose() {
      theme.stop();
      element.remove();
    },
  };
}
