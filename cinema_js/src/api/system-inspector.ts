// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { SystemPlayback, SystemScopeView } from './system.ts';
import { systemUnit } from './system.ts';
import { createSystemDiagram, type SystemDiagram } from './system-diagram.ts';
import { createSystemEvents, createSystemMeasures, type SystemPanel } from './system-panels.ts';
import { createSystemScopes, type SystemScopes } from './system-scopes.ts';
import {
  button,
  followTheme,
  formatTime,
  formatValue,
  make,
  type SystemTheme,
  shadowHost,
  unitKind,
} from './system-ui.ts';
import type { Viewer, ViewerHit } from './viewer.ts';

export type SystemInspectorOptions = {
  /** With a viewer: Fit and Isometric buttons, and picking a part plots the variables that move it. */
  viewer?: Viewer;
  /** Scopes to show in place of the recording's `views.scopes`. */
  scopes?: SystemScopeView[];
  /** Diagram height in CSS px; 340 by default. */
  diagramHeight?: number;
  /** Scope plot height in CSS px; 150 by default. */
  scopeHeight?: number;
  /** `light`, `dark`, or `auto` (the default) to follow the page. */
  theme?: SystemTheme;
};

export type SystemInspector = {
  element: HTMLElement;
  scopes: SystemScopes;
  diagram: SystemDiagram;
  events: SystemPanel;
  measures: SystemPanel;
  /** Changes the theme option of the inspector and its parts. */
  setTheme(theme: SystemTheme): void;
  /** Removes the UI. The playback stays available. */
  dispose(): void;
};

/**
 * Playback controls over the block diagram, scopes, event log and measures, in a block that
 * stacks into one column on narrow screens. Put it beside or below the viewer.
 */
export function createSystemInspector(
  container: HTMLElement,
  playback: SystemPlayback,
  options: SystemInspectorOptions = {},
): SystemInspector {
  const recording = playback.recording;
  const viewer = options.viewer;
  const { element, root } = shadowHost(`
    .transport { display:flex; flex-wrap:wrap; align-items:center; gap:8px 10px; padding:8px 10px; background:var(--bg); border:1px solid var(--line); border-radius:10px; }
    .transport input[type=range] { flex:1; min-width:140px; accent-color:var(--accent); padding:0; border:0; }
    .transport output { min-width:72px; }
    .motion { display:flex; flex-wrap:wrap; align-items:center; gap:6px 14px; padding:8px 10px; margin-top:8px; background:var(--bg); border:1px solid var(--line); border-radius:10px; }
    .motion[hidden] { display:none; }
    .motion label { display:inline-flex; align-items:center; gap:8px; min-width:0; flex-wrap:wrap; }
    .motion input[type=range] { width:min(220px,50vw); accent-color:var(--accent); padding:0; border:0; }
    .grid { display:grid; grid-template-columns:minmax(0,1fr) minmax(0,1fr); gap:10px; margin-top:10px; }
    .wide { grid-column:1 / -1; }
    @media (max-width:820px) { .grid { grid-template-columns:minmax(0,1fr); } }
  `);
  const bar = make('div', root, '', 'transport');
  bar.id = 'transport';
  const play = button('Play', bar, () => {
    if (playback.playing) playback.pause();
    else playback.play(Number(speed.value));
  });
  play.id = 'play';
  const step = (direction: number) => {
    playback.pause();
    playback.seek(playback.currentTime + direction * recording.recording.interval);
  };
  button('◀', bar, () => step(-1)).setAttribute('aria-label', 'Back one recording interval');
  button('▶', bar, () => step(1)).setAttribute('aria-label', 'Forward one recording interval');
  const time = make('input', bar);
  time.type = 'range';
  time.id = 'time';
  time.setAttribute('aria-label', 'Simulation time');
  time.min = String(playback.startTime);
  time.max = String(playback.endTime);
  time.step = 'any';
  time.oninput = () => {
    // Read the slider first: pausing redraws it at the current time.
    const seconds = Number(time.value);
    playback.pause();
    playback.seek(seconds);
  };
  const clock = make('output', bar);
  clock.id = 'clock';
  const speed = make('select', bar);
  speed.setAttribute('aria-label', 'Playback speed');
  for (const rate of [0.05, 0.1, 0.25, 0.5, 1, 2])
    make('option', speed, `${rate}×`).value = String(rate);
  speed.value = '1';
  speed.onchange = () => {
    if (playback.playing) playback.play(Number(speed.value));
  };
  if (viewer) {
    button('Fit', bar, () => viewer.camera.fit());
    button('Isometric', bar, () => viewer.camera.setView('iso'));
  }
  // Point traces and exaggeration sliders, when the recording has them.
  const motion = make('div', root, '', 'motion');
  motion.id = 'motion';
  const views = recording.views;
  motion.hidden = !views.traces.length && !views.exaggeration.length;
  if (views.traces.length) {
    const traces = button('Traces', motion, () => {
      playback.traces = !playback.traces;
      traces.setAttribute('aria-pressed', String(playback.traces));
    });
    traces.id = 'traces';
    traces.setAttribute('aria-pressed', String(playback.traces));
    traces.title = views.traces.map((t) => t.label ?? t.part).join(', ');
  }
  views.exaggeration.forEach((entry, i) => {
    // The slider goes from ×1 to the entry's factor on a log scale.
    const label = make('label', motion);
    make('span', label, entry.label);
    const slider = make('input', label);
    slider.type = 'range';
    slider.min = '0';
    slider.max = '1';
    slider.step = 'any';
    slider.value = '0';
    slider.dataset.exaggeration = String(i);
    slider.setAttribute('aria-label', `${entry.label} exaggeration`);
    const shown = make('output', label, '×1', 'muted');
    slider.oninput = () => {
      const top = Math.max(1, entry.factor);
      const factor = Number((top ** Number(slider.value)).toPrecision(3));
      shown.textContent = `×${formatValue(factor)}`;
      playback.setExaggeration(i, factor);
    };
  });
  const grid = make('div', root, '', 'grid');
  const diagramHost = make('div', grid, '', 'wide');
  const scopesHost = make('div', grid, '', 'wide');
  const eventsHost = make('div', grid);
  const measuresHost = make('div', grid);
  container.append(element);
  const theme = options.theme;
  const follower = followTheme(element, theme);
  const scopes = createSystemScopes(scopesHost, playback, {
    scopes: options.scopes,
    height: options.scopeHeight,
    theme,
  });
  const diagram = createSystemDiagram(diagramHost, playback, {
    scopes,
    height: options.diagramHeight,
    theme,
  });
  const events = createSystemEvents(eventsHost, playback, { theme });
  const measures = createSystemMeasures(measuresHost, playback, { theme });
  const update = () => {
    play.textContent = playback.playing ? 'Pause' : 'Play';
    clock.textContent = formatTime(playback.currentTime);
    time.value = String(playback.currentTime);
  };
  const unsubscribe = playback.onChange(update);
  const offPick = viewer?.on('pick', (event) => {
    const hit = (event.hits as ViewerHit[])[0];
    const part = [...playback.models].find(([, model]) => model.name === hit?.model)?.[0];
    const body = recording.bodies.find((b) => b.part === part);
    if (!part || !body) return;
    const chain: string[] = [];
    for (
      let at: typeof body | undefined = body;
      at;
      at = recording.bodies.find((b) => b.part === at?.parent)
    )
      chain.push(...at.motions.map((m) => m.variable));
    const byKind = new Map<string, string[]>();
    for (const variable of new Set(chain)) {
      const kind = unitKind(systemUnit(recording, variable));
      byKind.set(kind, [...(byKind.get(kind) ?? []), variable]);
    }
    scopes.show(
      [...byKind.values()].map((variables) => ({
        title: `${part} motion`,
        variables,
        unit: systemUnit(recording, variables[0]) || null,
      })),
    );
  });
  update();
  return {
    element,
    scopes,
    diagram,
    events,
    measures,
    setTheme(next) {
      follower.set(next);
      for (const part of [scopes, diagram, events, measures]) part.setTheme(next);
    },
    dispose() {
      unsubscribe();
      follower.stop();
      offPick?.();
      scopes.dispose();
      diagram.dispose();
      events.dispose();
      measures.dispose();
      element.remove();
    },
  };
}
