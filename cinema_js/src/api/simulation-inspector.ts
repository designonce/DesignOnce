// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { ownStyles, restoreOwnStyles } from './model.ts';
import type { SimulationJoint, SimulationPlayback } from './simulation.ts';
import { simulationGizmoShapes } from './simulation-gizmos.ts';
import type { Viewer, ViewerHit } from './viewer.ts';

export type SimulationInspectorOptions = {
  viewer?: Viewer;
  gizmoSizeMm?: number;
  forceFullScaleN?: number;
  torqueFullScaleNm?: number;
  maxLoadLengthMm?: number;
};

export type SimulationInspector = {
  element: HTMLElement;
  /** Removes the UI and restores model visibility and outlines. Playback remains available. */
  dispose(): void;
};

/** Mounts playback controls, part inspection, joint telemetry, plots, and event navigation. */
export function createSimulationInspector(
  container: HTMLElement,
  playback: SimulationPlayback,
  options: SimulationInspectorOptions = {},
): SimulationInspector {
  const data = playback.data;
  const viewer = options.viewer;
  const overlayName = `simulation-${crypto.randomUUID()}`;
  let showJoints = true;
  let showLoads = true;
  let forceScale = options.forceFullScaleN ?? 10;
  let torqueScale = options.torqueFullScaleNm ?? 10;
  let maxLoadLength = options.maxLoadLengthMm ?? 60;
  const element = document.createElement('section');
  const root = element.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = `
    :host { display:block; position:relative; width:100%; height:100%; color:#e7edf4; font:13px system-ui; pointer-events:none; }
    .inspector { pointer-events:auto; position:absolute; right:12px; top:12px; width:min(370px,calc(100% - 24px)); max-height:calc(100% - 108px); overflow:auto; border:1px solid #72859a50; border-radius:10px; background:#17212eee; backdrop-filter:blur(12px); box-shadow:0 8px 28px #0004; }
    .inspector > summary { padding:12px 16px; cursor:pointer; font-weight:600; }
    .content { padding:0 14px 14px; }
    .transport { pointer-events:auto; position:absolute; bottom:12px; left:12px; right:12px; padding:10px; border-radius:10px; background:#17212eee; backdrop-filter:blur(12px); }
    .tools { pointer-events:auto; position:absolute; top:12px; left:12px; display:flex; gap:6px; padding:8px; border-radius:8px; background:#17212eee; }
    .markers { position:absolute; inset:0; pointer-events:none; }
    .markers button { position:absolute; pointer-events:auto; transform:translate(10px,-125%); border-radius:20px; background:#17212e; border:1px solid #66c8ff; padding:3px 7px; font-size:11px; }
    select { color-scheme:dark; }
    * { box-sizing:border-box; } h2 { font-size:16px; margin:18px 0 10px; }
    .bar { display:flex; align-items:center; flex-wrap:wrap; gap:10px; margin:10px 0; }
    button, select { font:inherit; color:inherit; background:transparent; border:1px solid #78899a;
      border-radius:5px; padding:6px 10px; cursor:pointer; }
    button:hover { background:#78899a30; } button:focus-visible, select:focus-visible { outline:2px solid #e98a32; }
    input[type=range] { flex:1; min-width:160px; accent-color:#e98a32; }
    output, td { font-variant-numeric:tabular-nums; } .scroll { overflow:auto; }
    table { border-collapse:collapse; width:100%; white-space:nowrap; }
    th,td { padding:7px; border-bottom:1px solid #78899a40; text-align:left; }
    th { font-weight:500; } tr[aria-selected=true] { background:#e98a3220; }
    dl { display:grid; grid-template-columns:minmax(120px,1fr) 2fr; gap:6px 16px; }
    dt { opacity:.75; } dd { margin:0; overflow-wrap:anywhere; font-variant-numeric:tabular-nums; }
    .muted { opacity:.75; font-size:12px; } svg { display:block; width:100%; height:180px; cursor:crosshair; }
    .columns { display:grid; grid-template-columns:1fr; gap:4px; }
    @media(max-width:650px) { .columns { grid-template-columns:1fr; } .inspector { top:62px; max-height:calc(100% - 190px); } .transport { gap:6px; } }
  `;
  root.append(style);
  const sidebar = document.createElement('details');
  sidebar.className = 'inspector';
  sidebar.open = false;
  const summary = document.createElement('summary');
  summary.textContent = 'Inspect simulation';
  const content = document.createElement('div');
  content.className = 'content';
  sidebar.append(summary, content);
  root.append(sidebar);
  const node = <K extends keyof HTMLElementTagNameMap>(
    tag: K,
    text = '',
    parent: Node = content,
  ) => {
    const child = document.createElement(tag);
    child.textContent = text;
    parent.appendChild(child);
    return child;
  };
  const button = (text: string, parent: Node, action: () => void) => {
    const result = node('button', text, parent);
    result.type = 'button';
    result.onclick = action;
    return result;
  };
  const bar = node('div', '', root);
  bar.className = 'bar transport';
  const play = button('Play', bar, () => {
    if (playback.playing) playback.pause();
    else playback.play(Number(speed.value));
  });
  play.id = 'play';
  const step = (direction: number) => {
    playback.pause();
    const frames = direction > 0 ? data.frames : [...data.frames].reverse();
    const frame = frames.find(
      (frame) => direction * (frame.time_seconds - playback.currentTime) > 1e-9,
    );
    if (frame) playback.seek(frame.time_seconds);
  };
  button('◀', bar, () => step(-1)).setAttribute('aria-label', 'Previous frame');
  button('▶', bar, () => step(1)).setAttribute('aria-label', 'Next frame');
  const time = node('input', '', bar);
  time.type = 'range';
  time.id = 'time';
  time.setAttribute('aria-label', 'Simulation time');
  time.min = String(playback.startTime);
  time.max = String(playback.endTime);
  time.step = 'any';
  time.oninput = () => {
    const seconds = Number(time.value);
    playback.pause();
    playback.seek(seconds);
  };
  const clock = node('output', '', bar);
  clock.id = 'clock';
  const speed = node('select', '', bar);
  speed.setAttribute('aria-label', 'Playback speed');
  for (const rate of [0.25, 0.5, 1, 2]) {
    const option = node('option', `${rate}×`, speed);
    option.value = String(rate);
  }
  speed.value = '1';
  speed.onchange = () => {
    if (playback.playing) playback.play(Number(speed.value));
  };
  node('h2', 'Joints');
  const scroll = node('div');
  scroll.className = 'scroll';
  const table = node('table', '', scroll);
  table.id = 'joints';
  const header = node('tr', '', node('thead', '', table));
  for (const label of ['Joint', 'Position', 'Target', 'Motor effort']) node('th', label, header);
  const tbody = node('tbody', '', table);
  let selected = data.frames[0].joints[0]?.name ?? '';
  const rows = new Map<string, { row: HTMLTableRowElement; cells: HTMLTableCellElement[] }>();
  for (const joint of data.frames[0].joints) {
    const row = node('tr', '', tbody);
    button(joint.name, node('td', '', row), () => {
      selected = joint.name;
      sidebar.open = true;
      selectJoint();
    });
    rows.set(joint.name, { row, cells: Array.from({ length: 3 }, () => node('td', '', row)) });
  }
  if (!rows.size) node('p', 'This recording has no joint readings.');
  const columns = node('div');
  columns.className = 'columns';
  const jointPanel = node('section', '', columns);
  const title = node('h2', 'Joint details', jointPanel);
  const details = node('dl', '', jointPanel);
  details.id = 'joint-details';
  const partPanel = node('details', '', columns);
  partPanel.open = true;
  node('summary', 'Parts', partPanel);
  const partBar = node('div', '', partPanel);
  partBar.className = 'bar';
  const partSelect = node('select', '', partBar);
  partSelect.id = 'part';
  partSelect.setAttribute('aria-label', 'Inspect part');
  for (const part of data.parts) node('option', part.name, partSelect).value = part.name;
  const saved = [...playback.models.values()].map((model) =>
    ownStyles(model, ['visible', 'outline']),
  );
  const hidden = new Set(
    [...playback.models].flatMap(([name, model]) => {
      const style = model.style();
      return style && 'visible' in style && style.visible === false ? [name] : [];
    }),
  );
  let isolated = false;
  const visibility = () => {
    for (const [name, model] of playback.models) {
      model.style({ visible: !hidden.has(name) && (!isolated || name === partSelect.value) });
    }
  };
  const hide = button('Hide part', partBar, () => {
    if (hidden.has(partSelect.value)) hidden.delete(partSelect.value);
    else hidden.add(partSelect.value);
    hide.textContent = hidden.has(partSelect.value) ? 'Show part' : 'Hide part';
    visibility();
  });
  const isolate = button('Isolate part', partBar, () => {
    isolated = !isolated;
    isolate.textContent = isolated ? 'Show assembly' : 'Isolate part';
    visibility();
  });
  const partDetails = node('dl', '', partPanel);
  partDetails.id = 'part-details';
  partSelect.onchange = () => {
    hide.textContent = hidden.has(partSelect.value) ? 'Show part' : 'Hide part';
    visibility();
    update();
  };
  const plotBar = node('div');
  plotBar.className = 'bar';
  node('h2', 'Joint history', plotBar);
  const metric = node('select', '', plotBar);
  metric.id = 'metric';
  metric.setAttribute('aria-label', 'Plot quantity');
  for (const [value, label] of [
    ['position', 'Position and target'],
    ['motor_effort', 'Motor effort'],
  ]) {
    node('option', label, metric).value = value;
  }
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 600 180');
  svg.setAttribute('role', 'img');
  content.append(svg);
  const svgNode = (tag: string, attrs: Record<string, string>) => {
    const result = document.createElementNS(svg.namespaceURI, tag);
    for (const [key, value] of Object.entries(attrs)) result.setAttribute(key, value);
    svg.append(result);
    return result;
  };
  const trace = svgNode('path', { fill: 'none', stroke: '#e98a32', 'stroke-width': '2' });
  const targetTrace = svgNode('path', {
    fill: 'none',
    stroke: '#8cabbf',
    'stroke-dasharray': '4 3',
  });
  const cursor = svgNode('line', { y1: '12', y2: '158', stroke: 'currentColor', opacity: '.6' });
  const plotLabel = node('p');
  plotLabel.className = 'muted';
  const x = (seconds: number) =>
    12 + (576 * (seconds - playback.startTime)) / (playback.endTime - playback.startTime || 1);
  svg.onclick = (event) => {
    const rect = svg.getBoundingClientRect();
    const fraction = Math.max(
      0,
      Math.min(1, (((event.clientX - rect.left) / rect.width) * 600 - 12) / 576),
    );
    playback.pause();
    playback.seek(playback.startTime + fraction * (playback.endTime - playback.startTime));
  };
  const number = (value: number | null | undefined, unit = '') =>
    value == null ? 'Not recorded' : `${value.toFixed(3)}${unit ? ` ${unit}` : ''}`;
  const values = (list: HTMLDListElement, pairs: [string, string][]) => {
    list.replaceChildren();
    for (const [key, value] of pairs) {
      node('dt', key, list);
      node('dd', value, list);
    }
  };
  const drawPlot = () => {
    const field = metric.value as 'position' | 'motor_effort';
    const points = data.frames.map((frame) => ({
      time: frame.time_seconds,
      joint: frame.joints.find((joint) => joint.name === selected),
    }));
    const numbers = points.flatMap(({ joint }) => {
      const v = joint?.[field];
      return [
        ...(v == null ? [] : [v]),
        ...(field === 'position' && joint?.target != null ? [joint.target] : []),
      ];
    });
    let min = Infinity;
    let max = -Infinity;
    for (const value of numbers) {
      min = Math.min(min, value);
      max = Math.max(max, value);
    }
    const path = (key: keyof SimulationJoint) => {
      let pen = false;
      return points
        .map(({ time, joint }) => {
          const value = joint?.[key];
          if (typeof value !== 'number') {
            pen = false;
            return '';
          }
          const command = pen ? 'L' : 'M';
          pen = true;
          return `${command}${x(time).toFixed(2)},${(158 - (146 * (value - min)) / (max - min || 1)).toFixed(2)}`;
        })
        .join(' ');
    };
    trace.setAttribute('d', path(field));
    targetTrace.setAttribute('d', field === 'position' ? path('target') : '');
    const rotary =
      data.frames[0].joints.find((joint) => joint.name === selected)?.kind === 'revolute';
    const unit = field === 'position' ? (rotary ? '°' : 'mm') : rotary ? 'N m' : 'N';
    const description = numbers.length
      ? `${selected}: ${number(min, unit)} to ${number(max, unit)}. Time ${playback.startTime}–${playback.endTime} s. Orange: measured; dashed: target. Click the plot to seek.`
      : 'No samples recorded for this quantity.';
    plotLabel.textContent = description;
    svg.setAttribute('aria-label', description);
  };
  metric.onchange = drawPlot;
  node(
    'p',
    'Motor loads are signed along the positive joint axis, sampled at the final solver substep. Constraint reaction loads are not recorded. Blue double cones show torque; orange single cones show force. Arrows grow rapidly near zero, then linearly.',
  ).className = 'muted';
  node('h2', 'Events');
  const events = node('div');
  events.id = 'events';
  const grouped = new Map<string, { time: number; count: number }>();
  for (const event of data.events) {
    const item = grouped.get(event.message);
    if (item) item.count += 1;
    else grouped.set(event.message, { time: event.time_seconds, count: 1 });
  }
  for (const [message, event] of grouped)
    button(`${event.time.toFixed(3)} s · ${message} (${event.count} samples)`, events, () => {
      playback.pause();
      playback.seek(event.time);
    });
  if (!grouped.size) events.textContent = 'No collision or obstruction events recorded.';
  const settings = node('details');
  node('summary', 'Simulation settings', settings);
  const settingsList = node('dl', '', settings);
  values(settingsList, [
    ['Kind', data.kind],
    ['Frames', String(data.frames.length)],
    ['Gravity (mm/s²)', data.settings?.gravity_mm_s2.join(', ') ?? 'Not recorded'],
    ['Timestep', number(data.settings?.timestep_seconds, 's')],
  ]);
  for (const [label, initial, setScale] of [
    [
      'Force at max length (N)',
      forceScale,
      (value: number) => {
        forceScale = value;
      },
    ],
    [
      'Torque at max length (N m)',
      torqueScale,
      (value: number) => {
        torqueScale = value;
      },
    ],
    [
      'Maximum arrow length (mm)',
      maxLoadLength,
      (value: number) => {
        maxLoadLength = value;
      },
    ],
  ] as const) {
    const row = node('label', label, settings);
    row.className = 'bar';
    const input = node('input', '', row);
    input.type = 'number';
    input.min = '0.001';
    input.step = 'any';
    input.value = String(initial);
    input.style.width = '80px';
    input.onchange = () => {
      const value = Number(input.value);
      if (!Number.isFinite(value) || value <= 0) {
        input.setCustomValidity('Use a positive scale');
        input.reportValidity();
        return;
      }
      input.setCustomValidity('');
      setScale(value);
      drawGizmos();
    };
  }
  const update = () => {
    const frame = playback.frame;
    play.textContent = playback.playing ? 'Pause' : 'Play';
    clock.textContent = `${playback.currentTime.toFixed(3)} s`;
    time.value = String(playback.currentTime);
    cursor.setAttribute('x1', String(x(playback.currentTime)));
    cursor.setAttribute('x2', String(x(playback.currentTime)));
    for (const joint of frame.joints) {
      const row = rows.get(joint.name);
      if (!row) continue;
      row.row.setAttribute('aria-selected', String(joint.name === selected));
      const unit = joint.kind === 'revolute' ? '°' : 'mm';
      [
        number(joint.position, unit),
        number(joint.target, unit),
        number(joint.motor_effort, joint.kind === 'revolute' ? 'N m' : 'N'),
      ].forEach((value, index) => {
        row.cells[index].textContent = value;
      });
    }
    const joint = frame.joints.find((joint) => joint.name === selected);
    const definition = data.joints?.find((joint) => joint.name === selected);
    title.textContent = selected ? `Joint: ${selected}` : 'Joint details';
    if (joint)
      values(details, [
        ['Type', joint.kind],
        ['Connection', definition ? `${definition.parent} → ${definition.child}` : 'Not recorded'],
        [
          'Limits',
          definition
            ? definition.limits
                .map((v) => number(v, joint.kind === 'revolute' ? '°' : 'mm'))
                .join(' to ')
            : 'Not recorded',
        ],
        [
          'Target error',
          joint.target == null
            ? 'Not recorded'
            : number(joint.target - joint.position, joint.kind === 'revolute' ? '°' : 'mm'),
        ],
        ['Motor limit', number(joint.max_effort, joint.kind === 'revolute' ? 'N m' : 'N')],
        ['Response', number(joint.response_hz, 'Hz')],
        ['Damping ratio', number(joint.damping_ratio)],
        ['Anchor (world mm)', joint.anchor_mm?.map((v) => number(v)).join(', ') ?? 'Not recorded'],
        ['Axis (world)', joint.axis?.map((v) => number(v)).join(', ') ?? 'Not recorded'],
      ]);
    const part = data.parts.find((part) => part.name === partSelect.value);
    const pose = frame.parts.find((part) => part.name === partSelect.value);
    values(partDetails, [
      ['Body', part?.body ?? 'Not recorded'],
      ['Mass', number(part?.mass_kg, 'kg')],
      ['Translation (mm)', pose?.position_mm.map((v) => number(v)).join(', ') ?? 'Not recorded'],
      [
        'Rotation (quaternion XYZW)',
        pose?.rotation_xyzw.map((v) => number(v)).join(', ') ?? 'Not recorded',
      ],
    ]);
  };
  const selectJoint = () => {
    for (const item of saved) restoreOwnStyles(item);
    const definition = data.joints?.find((joint) => joint.name === selected);
    if (definition)
      for (const name of [definition.parent, definition.child])
        playback.models.get(name)?.style({ outline: '#e98a32' });
    visibility();
    drawPlot();
    update();
    drawGizmos();
  };
  const markers = node('div', '', root);
  markers.className = 'markers';
  root.insertBefore(markers, sidebar);
  const markerButtons = new Map(
    data.frames[0].joints.map((joint) => {
      const marker = button(joint.name, markers, () => {
        selected = joint.name;
        sidebar.open = true;
        selectJoint();
      });
      marker.setAttribute('aria-label', `Inspect joint ${joint.name}`);
      marker.dataset.joint = joint.name;
      return [joint.name, marker];
    }),
  );
  const projectMarkers = () => {
    for (const joint of playback.frame.joints) {
      const marker = markerButtons.get(joint.name);
      if (!marker) continue;
      const at = joint.anchor_mm && viewer?.screenPosition(joint.anchor_mm);
      marker.hidden = !showJoints || !at?.visible;
      if (at) {
        marker.style.left = `${at.x}px`;
        marker.style.top = `${at.y}px`;
      }
    }
  };
  const drawGizmos = () => {
    viewer?.setOverlay(
      overlayName,
      simulationGizmoShapes(playback.frame, {
        joints: showJoints,
        loads: showLoads,
        sizeMm: options.gizmoSizeMm,
        forceFullScaleN: forceScale,
        torqueFullScaleNm: torqueScale,
        maxLoadLengthMm: maxLoadLength,
        selected,
      }),
    );
    projectMarkers();
  };
  const tools = node('div', '', root);
  tools.className = 'tools';
  if (viewer) {
    button('Fit', tools, () => viewer.camera.fit());
    button('Isometric', tools, () => viewer.camera.setView('iso'));
    const axes = button('Joints', tools, () => {
      showJoints = !showJoints;
      axes.setAttribute('aria-pressed', String(showJoints));
      drawGizmos();
    });
    axes.setAttribute('aria-pressed', 'true');
    const loads = button('Motor loads', tools, () => {
      showLoads = !showLoads;
      loads.setAttribute('aria-pressed', String(showLoads));
      drawGizmos();
    });
    loads.setAttribute('aria-pressed', 'true');
  }
  const offCamera = viewer?.on('camerachange', projectMarkers);
  const offPick = viewer?.on('pick', (event) => {
    const hit = (event.hits as ViewerHit[])[0];
    const part = [...playback.models].find(([, model]) => model.name === hit?.model);
    if (!part) return;
    partSelect.value = part[0];
    const joint = data.joints?.find((joint) => joint.child === part[0]);
    if (joint) selected = joint.name;
    sidebar.open = true;
    partPanel.open = true;
    selectJoint();
  });
  const unsubscribe = playback.onChange(() => {
    update();
    drawGizmos();
  });
  selectJoint();
  container.append(element);
  drawGizmos();
  return {
    element,
    dispose() {
      unsubscribe();
      offCamera?.();
      offPick?.();
      viewer?.setOverlay(overlayName, null);
      for (const item of saved) restoreOwnStyles(item);
      element.remove();
    },
  };
}
