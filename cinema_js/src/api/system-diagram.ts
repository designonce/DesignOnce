// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { SystemGroup, SystemRecording, SystemScopeView } from './system.ts';
import { recordedSystemVariables, sampleSystem, systemUnit } from './system.ts';
import type { SystemScopes } from './system-scopes.ts';
import {
  button,
  followTheme,
  formatValue,
  make,
  type SystemSource,
  type SystemTheme,
  shadowHost,
  shortName,
  systemClock,
  unitKind,
} from './system-ui.ts';

/**
 * A block at one level of the diagram. `kind` is the component's kind, or for things that sit
 * directly at this level: `element` kinds, `signal`, `node`, and `inport`, `outport` and `physical`
 * for the level's connections to the outside.
 */
export type SystemDiagramBlock = {
  id: string;
  label: string;
  kind: string;
  /** The component this block shows, if it is one. */
  component: string | null;
  /** The number of components inside it; a block with any can be opened. */
  children: number;
  /** Variables wired into and out of the block, in wire order. */
  inputs: string[];
  outputs: string[];
  column: number;
  x: number;
  y: number;
  w: number;
  h: number;
};
/** A signal: `variable` read by `to`, written by `from`. */
export type SystemDiagramWire = { variable: string; unit: string; from: string; to: string };
/** A physical node joining blocks through the elements on it. */
export type SystemDiagramJunction = {
  node: string;
  domain: string;
  blocks: string[];
  /** Where each block's line meets the lane, in `blocks` order. */
  taps: number[];
  x: number;
  y: number;
};
/** A constraint group drawn around the lanes of its nodes at this level. */
export type SystemDiagramGroup = {
  kind: string;
  /** The group's nodes that have a lane at this level. */
  nodes: string[];
  elements: string[];
  x: number;
  y: number;
  w: number;
  h: number;
};
export type SystemDiagramModel = {
  /** The component shown, or null for the whole model. */
  path: string | null;
  crumbs: { path: string | null; label: string }[];
  blocks: SystemDiagramBlock[];
  wires: SystemDiagramWire[];
  junctions: SystemDiagramJunction[];
  groups: SystemDiagramGroup[];
};
export type SystemDiagramModelOptions = {
  /** Wire parameters to their readers; false by default. */
  parameters?: boolean;
};

const SKIPPED_KINDS = new Set(['time', 'parameter']);
const SIZE = { component: [150, 48], direct: [112, 36], port: [92, 20] };

/** The component that holds `path`: its `parent`, else its longest dotted prefix that is a component. */
function parents(recording: SystemRecording): Map<string, string | null> {
  const paths = new Set(recording.metadata.components.map((c) => c.path));
  return new Map(
    recording.metadata.components.map((component) => {
      if (component.parent != null) return [component.path, component.parent];
      const parts = component.path.split('.');
      for (let n = parts.length - 1; n > 0; n--) {
        const prefix = parts.slice(0, n).join('.');
        if (paths.has(prefix)) return [component.path, prefix];
      }
      return [component.path, null];
    }),
  );
}

/**
 * The blocks, wires and physical junctions of one level: the children of component `path` (or
 * the top-level components), and what the level holds directly. Signal wires come from each
 * variable's `readers`; physical junctions from element `terms`. Things outside the level become
 * inports, outports and physical ports.
 */
export function systemDiagramModel(
  recording: SystemRecording,
  path: string | null,
  options: SystemDiagramModelOptions = {},
): SystemDiagramModel {
  const meta = recording.metadata;
  const parentOf = parents(recording);
  const components = new Map(meta.components.map((c) => [c.path, c]));
  if (path !== null && !components.has(path)) path = null;
  const childCount = new Map<string, number>();
  for (const parent of parentOf.values())
    if (parent !== null) childCount.set(parent, (childCount.get(parent) ?? 0) + 1);
  const variables = new Map(meta.variables.map((v) => [v.id, v]));
  const elements = new Map(meta.elements.map((e) => [e.id, e]));
  const nodes = new Map(meta.nodes.map((n) => [n.id, n]));
  const known = (id: string | null | undefined) => (id != null && components.has(id) ? id : null);
  const nodeOwner = (node: string) => {
    const across = variables.get(`${node}.across`) ?? variables.get(`${node}.position`);
    if (across) return known(across.component);
    const parts = node.split('.');
    for (let n = parts.length - 1; n > 0; n--) {
      const prefix = parts.slice(0, n).join('.');
      if (components.has(prefix)) return prefix;
    }
    return null;
  };
  /** The child of `path` that holds `owner`, `''` if `owner` is `path`, or null if outside. */
  const visible = (owner: string | null): string | null => {
    if (owner === path) return '';
    let current = owner;
    while (current !== null) {
      const parent = parentOf.get(current) ?? null;
      if (parent === path) return current;
      current = parent;
    }
    return null;
  };
  const blocks = new Map<string, SystemDiagramBlock>();
  const order: string[] = [];
  const block = (
    id: string,
    label: string,
    kind: string,
    component: string | null,
    size: number[],
  ) => {
    let found = blocks.get(id);
    if (!found) {
      found = {
        id,
        label,
        kind,
        component,
        children: component ? (childCount.get(component) ?? 0) : 0,
        inputs: [],
        outputs: [],
        column: 0,
        x: 0,
        y: 0,
        w: size[0],
        h: size[1],
      };
      blocks.set(id, found);
      order.push(id);
    }
    return found;
  };
  for (const component of meta.components)
    if (visible(component.path) === component.path)
      block(
        component.path,
        component.label || shortName(component.path, path),
        component.kind,
        component.path,
        SIZE.component,
      );
  /** The block of an entity held directly at this level. */
  const direct = (id: string): string => {
    const element = elements.get(id);
    if (element)
      return block(`element:${id}`, shortName(id, path), element.kind, null, SIZE.direct).id;
    const node = nodes.get(id);
    if (node) return block(`node:${id}`, shortName(id, path), 'node', null, SIZE.direct).id;
    return block(`signal:${id}`, shortName(id, path), 'signal', null, SIZE.direct).id;
  };
  /** The entity a variable belongs to: its node or element for network variables, else itself. */
  const entityOf = (variable: string) => {
    const cut = variable.lastIndexOf('.');
    const base = cut > 0 ? variable.slice(0, cut) : variable;
    return nodes.has(base) || elements.has(base) ? base : variable;
  };
  /** The block an entity with `owner` shows as at this level, or null if outside it. */
  const place = (owner: string | null, entity: string): string | null => {
    const at = visible(known(owner));
    if (at === null) return null;
    return at === '' ? direct(entity) : at;
  };

  const wires: SystemDiagramWire[] = [];
  const seen = new Set<string>();
  const wire = (variable: string, from: string, to: string) => {
    const key = `${variable}\u0000${from}\u0000${to}`;
    if (from === to || seen.has(key)) return;
    seen.add(key);
    wires.push({ variable, unit: systemUnit(recording, variable), from, to });
  };
  for (const variable of meta.variables) {
    if (SKIPPED_KINDS.has(variable.kind) && !(options.parameters && variable.kind === 'parameter'))
      continue;
    const targets = variable.readers.flatMap((reader) => {
      const readVariable = variables.get(reader);
      const element = elements.get(reader);
      if (!readVariable && !element) return [];
      const owner = readVariable ? readVariable.component : (element?.component ?? null);
      return [place(owner, readVariable ? entityOf(reader) : reader)];
    });
    if (!targets.length) continue;
    const from = place(variable.component, entityOf(variable.id));
    for (const to of targets) {
      if (from === null && to === null) continue;
      const source =
        from ??
        block(`in:${variable.id}`, shortName(variable.id, path), 'inport', null, SIZE.port).id;
      const target =
        to ??
        block(`out:${variable.id}`, shortName(variable.id, path), 'outport', null, SIZE.port).id;
      wire(variable.id, source, target);
    }
  }

  const junctions: SystemDiagramJunction[] = [];
  for (const node of meta.nodes) {
    if (node.reference) continue;
    const touching = new Set<string>();
    let outside = false;
    const owned = nodeOwner(node.id);
    const ownerAt = visible(owned);
    if (ownerAt === null) outside = true;
    else if (ownerAt !== '') touching.add(ownerAt);
    else if (blocks.has(`node:${node.id}`)) touching.add(`node:${node.id}`);
    for (const element of meta.elements) {
      if (!element.terms.some((term) => term.node === node.id)) continue;
      const at = place(element.component, element.id);
      if (at === null) outside = true;
      else touching.add(at);
    }
    if (touching.size === 0 || (touching.size === 1 && !outside)) continue;
    if (outside)
      touching.add(
        block(`physical:${node.id}`, shortName(node.id, path), 'physical', null, SIZE.port).id,
      );
    junctions.push({
      node: node.id,
      domain: node.domain,
      blocks: [...touching],
      taps: [],
      x: 0,
      y: 0,
    });
  }

  for (const w of wires) {
    const from = blocks.get(w.from);
    const to = blocks.get(w.to);
    if (from && !from.outputs.includes(w.variable)) from.outputs.push(w.variable);
    if (to && !to.inputs.includes(w.variable)) to.inputs.push(w.variable);
  }
  // A component's declared signal ports show as pins even when nothing at this level is wired to them.
  for (const b of blocks.values()) {
    const ports = b.component ? (components.get(b.component)?.ports ?? []) : [];
    for (const port of ports) {
      const list = port.dir === 'in' ? b.inputs : port.dir === 'out' ? b.outputs : null;
      if (list && !list.includes(port.var)) list.push(port.var);
    }
  }
  // Blocks are as wide as their text: about 7 px a character for titles, 5.7 px at 10 px.
  for (const b of blocks.values()) {
    const pinText = (list: string[]) =>
      Math.max(0, ...list.map((v) => (shortName(v, b.component).split('.').pop() ?? '').length));
    const title = b.label.length * (b.component ? 7 : 6.2) + 20;
    const pins = b.component ? (pinText(b.inputs) + pinText(b.outputs)) * 5.7 + 30 : 0;
    b.w = Math.ceil(Math.max(b.w, title, pins, b.kind.length * 5.7 + 16));
  }
  const groups = layout(
    order.map((id) => blocks.get(id) as SystemDiagramBlock),
    wires,
    junctions,
    meta.groups,
  );

  const crumbs: { path: string | null; label: string }[] = [];
  for (let at: string | null = path; at !== null; at = parentOf.get(at) ?? null) {
    const component = components.get(at);
    crumbs.unshift({ path: at, label: component?.label || at });
  }
  crumbs.unshift({ path: null, label: meta.name || 'Model' });
  return {
    path,
    crumbs,
    blocks: order.map((id) => blocks.get(id) as SystemDiagramBlock),
    wires,
    junctions,
    groups,
  };
}

const COLUMN_GAP = 90;
const ROW_GAP = 30;
const PORT_GAP = 12;
const isPortKind = (kind: string) => kind === 'inport' || kind === 'outport' || kind === 'physical';

/**
 * Layered by signal flow. Columns come from the longest path along signal wires (wires that
 * close a loop are left out); the blocks of each column are ordered to cross fewer wires, then
 * moved level with the blocks they connect to. Blocks joined only through physical nodes go in a
 * row below. Each node is a lane under the blocks; lanes that do not overlap share a row. Returns
 * the constraint groups, each around the lanes of its nodes.
 */
function layout(
  blocks: SystemDiagramBlock[],
  wires: SystemDiagramWire[],
  junctions: SystemDiagramJunction[],
  groupList: readonly SystemGroup[],
): SystemDiagramGroup[] {
  const index = new Map(blocks.map((b, i) => [b.id, i]));
  const next = blocks.map(() => [] as number[]);
  for (const w of wires) {
    const a = index.get(w.from);
    const b = index.get(w.to);
    if (a !== undefined && b !== undefined && !next[a].includes(b)) next[a].push(b);
  }
  const state = blocks.map(() => 0);
  const forward = blocks.map(() => [] as number[]);
  const visit = (i: number) => {
    state[i] = 1;
    for (const j of next[i]) {
      if (state[j] === 1) continue;
      forward[i].push(j);
      if (state[j] === 0) visit(j);
    }
    state[i] = 2;
  };
  const sources = blocks
    .map((b, i) => [b, i] as const)
    .sort(([a], [b]) => Number(b.kind === 'inport') - Number(a.kind === 'inport'));
  for (const [, i] of sources) if (state[i] === 0) visit(i);
  const column = blocks.map(() => 0);
  let changed = true;
  for (let pass = 0; changed && pass <= blocks.length; pass++) {
    changed = false;
    forward.forEach((targets, i) => {
      for (const j of targets)
        if (column[j] < column[i] + 1) {
          column[j] = column[i] + 1;
          changed = true;
        }
    });
  }
  const isPort = (b: SystemDiagramBlock) => ['inport', 'physical'].includes(b.kind);
  const hasPorts = blocks.some(isPort);
  blocks.forEach((b, i) => {
    if (!isPort(b) && hasPorts) column[i] = Math.max(column[i], 1);
  });
  const last = Math.max(0, ...blocks.map((b, i) => (b.kind === 'outport' ? 0 : column[i])));
  blocks.forEach((b, i) => {
    if (b.kind === 'outport') column[i] = last + 1;
    if (isPort(b)) column[i] = 0;
    b.column = column[i];
    b.h = Math.max(
      b.h,
      16 * (Math.max(b.inputs.length, b.outputs.length) + 1) + (b.component ? 18 : 0),
    );
  });
  // Blocks joined only through physical nodes go in a row below, in columns where no wired
  // block on a node sits, so the lines down to the node lanes do not cross other blocks.
  const wiredIds = new Set(wires.flatMap((w) => [w.from, w.to]));
  const inRows = blocks.filter((b) => wiredIds.has(b.id) || isPort(b) || b.kind === 'outport');
  const below = blocks.filter((b) => !inRows.includes(b));
  if (inRows.length === 0) inRows.push(...below.splice(0, below.length));
  const onNodes = new Set(junctions.flatMap((j) => j.blocks));
  const taken = new Set(inRows.filter((b) => onNodes.has(b.id)).map((b) => b.column));
  const order = [...new Set([...junctions.flatMap((j) => j.blocks), ...below.map((b) => b.id)])];
  below.sort((a, b) => order.indexOf(a.id) - order.indexOf(b.id));
  let free = hasPorts ? 1 : 0;
  for (const b of below) {
    while (taken.has(free)) free += 1;
    b.column = free;
    free += 1;
  }

  // Order each column by the mean position of its neighbours in the columns before, then
  // after, a few times over.
  const byId = new Map(blocks.map((b) => [b.id, b]));
  const neighbours = new Map<string, string[]>();
  for (const w of wires) {
    if (w.from === w.to) continue;
    neighbours.set(w.from, [...(neighbours.get(w.from) ?? []), w.to]);
    neighbours.set(w.to, [...(neighbours.get(w.to) ?? []), w.from]);
  }
  const columns = new Map<number, SystemDiagramBlock[]>();
  for (const b of inRows) columns.set(b.column, [...(columns.get(b.column) ?? []), b]);
  const sorted = [...columns.keys()].sort((a, b) => a - b);
  const position = new Map<string, number>();
  const rank = (list: SystemDiagramBlock[]) =>
    list.forEach((b, i) => {
      position.set(b.id, list.length > 1 ? i / (list.length - 1) : 0.5);
    });
  for (const c of sorted) rank(columns.get(c) ?? []);
  const sweep = (order: number[], before: boolean) => {
    for (const c of order) {
      const list = columns.get(c) ?? [];
      const weights = new Map(
        list.map((b) => {
          const near = (neighbours.get(b.id) ?? [])
            .map((id) => byId.get(id))
            .filter((n) => n && inRows.includes(n) && (before ? n.column < c : n.column > c))
            .map((n) => position.get((n as SystemDiagramBlock).id) as number);
          const own = position.get(b.id) as number;
          return [b.id, near.length ? near.reduce((s, v) => s + v, 0) / near.length : own];
        }),
      );
      list.sort((a, b) => (weights.get(a.id) as number) - (weights.get(b.id) as number));
      rank(list);
    }
  };
  for (let pass = 0; pass < 4; pass++) {
    sweep(sorted.slice(1), true);
    sweep(sorted.slice(0, -1).reverse(), false);
  }
  sweep(sorted.slice(1), true);

  // Columns as wide as their widest block.
  const widths = new Map<number, number>();
  for (const b of blocks) widths.set(b.column, Math.max(widths.get(b.column) ?? 0, b.w));
  const left = new Map<number, number>();
  let x = 0;
  for (const c of [...widths.keys()].sort((a, b) => a - b)) {
    left.set(c, x);
    x += (widths.get(c) ?? 0) + COLUMN_GAP;
  }
  for (const b of blocks)
    b.x = (left.get(b.column) ?? 0) + ((widths.get(b.column) ?? b.w) - b.w) / 2;

  // Each block level with the middle of the blocks it connects to in earlier columns, without
  // overlapping the one above it; then the first column level with what it feeds.
  const gap = (b: SystemDiagramBlock) => (isPortKind(b.kind) ? PORT_GAP : ROW_GAP);
  const placed = new Set<string>();
  const stack = (list: SystemDiagramBlock[], earlier: boolean) => {
    let bottom = Number.NEGATIVE_INFINITY;
    for (const b of list) {
      const near = (neighbours.get(b.id) ?? [])
        .map((id) => byId.get(id))
        .filter(
          (n): n is SystemDiagramBlock =>
            !!n && placed.has(n.id) && (earlier ? n.column < b.column : n.column > b.column),
        );
      const wanted = near.length
        ? near.reduce((s, n) => s + n.y + n.h / 2, 0) / near.length - b.h / 2
        : bottom;
      b.y = Math.max(Number.isFinite(wanted) ? wanted : 0, bottom);
      bottom = b.y + b.h + gap(b);
      placed.add(b.id);
    }
  };
  for (const c of sorted) stack(columns.get(c) ?? [], true);
  if (sorted.length > 1) stack(columns.get(sorted[0]) ?? [], false);
  const top = Math.min(0, ...inRows.map((b) => b.y));
  for (const b of inRows) b.y -= top;

  const rowsBottom = Math.max(0, ...inRows.map((b) => b.y + b.h));
  const belowTop = inRows.some((b) => wiredIds.has(b.id) || isPort(b)) ? rowsBottom + 40 : 0;
  for (const b of below) b.y = belowTop;

  // Lanes: a block on several nodes has its lines side by side. Lanes whose spans (with their
  // label) do not overlap share a row.
  const nodesOf = new Map<string, string[]>();
  for (const junction of junctions)
    for (const id of junction.blocks) nodesOf.set(id, [...(nodesOf.get(id) ?? []), junction.node]);
  const bottom = Math.max(0, ...blocks.map((b) => b.y + b.h));
  const rows: [number, number][][] = [];
  for (const junction of junctions) {
    junction.taps = junction.blocks.map((id) => {
      const b = byId.get(id);
      if (!b) return 0;
      const shared = nodesOf.get(id) ?? [];
      return b.x + b.w / 2 + (shared.indexOf(junction.node) - (shared.length - 1) / 2) * 10;
    });
    const from = Math.min(...junction.taps) - 8;
    const to = Math.max(...junction.taps) + 12 + junction.node.length * 5.7;
    let row = rows.findIndex((spans) => spans.every(([a, b]) => to < a || from > b));
    if (row < 0) row = rows.push([]) - 1;
    rows[row].push([from, to]);
    junction.x = junction.taps.reduce((s, v) => s + v, 0) / Math.max(1, junction.taps.length);
    junction.y = bottom + 24 + row * 14;
  }

  const groups: SystemDiagramGroup[] = [];
  for (const group of groupList) {
    const lanes = junctions.filter((j) => group.members.includes(j.node));
    if (!lanes.length) continue;
    const xs = lanes.flatMap((j) => j.taps);
    const ys = lanes.map((j) => j.y);
    const right = Math.max(...lanes.map((j) => Math.max(...j.taps) + 12 + j.node.length * 5.7));
    const pad = 4 * groups.length;
    const x0 = Math.min(...xs) - 12 - pad;
    groups.push({
      kind: group.kind,
      nodes: lanes.map((j) => j.node),
      elements: [...(group.elements ?? [])],
      x: x0,
      y: Math.min(...ys) - 8 - pad,
      w: right - x0 + 6 + pad,
      h: Math.max(...ys) - Math.min(...ys) + 16 + 2 * pad,
    });
  }
  return groups;
}

export type SystemDiagramOptions = {
  /** Scopes that a block's outputs and probed wires are plotted in. */
  scopes?: SystemScopes;
  /** The component to show first; the whole model by default. */
  path?: string | null;
  /** The most height the diagram takes, in CSS px, before it scrolls; 340 by default. */
  height?: number;
  /**
   * The smallest text size, in CSS px, that Fit shrinks the diagram to; 10 by default. A level
   * wider than the container at that size scrolls instead.
   */
  minTextSize?: number;
  /** Wire parameters to their readers; false by default. */
  parameters?: boolean;
  /** `light`, `dark`, or `auto` (the default) to follow the page. */
  theme?: SystemTheme;
  /** Called when a block is selected or the selection is cleared. */
  onSelect?: (block: SystemDiagramBlock | null) => void;
  /** Called when a wire is clicked. */
  onProbe?: (variable: string) => void;
};

export type SystemDiagram = {
  element: HTMLElement;
  /** The component shown, or null for the whole model. */
  readonly path: string | null;
  readonly model: SystemDiagramModel;
  /** CSS px per diagram unit; text is drawn at 10 to 12 units. */
  readonly scale: number;
  /** Shows the inside of a component, or the whole model for null. */
  open(path: string | null): void;
  /** Selects a block by id at the current level; null clears the selection. */
  select(id: string | null): void;
  /** Fits the level to the width, no smaller than the minimum text size. */
  fit(): void;
  /** Zooms by `factor` about the middle of the view. */
  zoom(factor: number): void;
  /** Changes the theme option. */
  setTheme(theme: SystemTheme): void;
  dispose(): void;
};

const SVG = 'http://www.w3.org/2000/svg';
/** The smallest font in the diagram, in diagram units. */
const SMALLEST_FONT = 10;

/**
 * An SVG block diagram of a system recording's components, one level at a time. Click a block
 * to select it and plot its outputs; open a block with children by double-click, Enter or the
 * Open button; click a wire to add it to the probe scope. Wires show their values at the
 * playback time. Fit shows the level across the width, but text never below `minTextSize`: a
 * wide level scrolls. Ctrl or ⌘ with the wheel, a pinch, or − and + zoom; dragging pans.
 */
export function createSystemDiagram(
  container: HTMLElement,
  source: SystemSource,
  options: SystemDiagramOptions = {},
): SystemDiagram {
  const clock = systemClock(source);
  const recording = clock.recording;
  const recorded = new Set(recordedSystemVariables(recording));
  const maxHeight = options.height ?? 340;
  const minScale = (options.minTextSize ?? 10) / SMALLEST_FONT;
  let path = options.path ?? null;
  let model = systemDiagramModel(recording, path, options);
  let selected: string | null = null;
  let showValues = true;
  const { element, root } = shadowHost(`
    nav { display:flex; flex-wrap:wrap; align-items:center; gap:4px; min-width:0; }
    nav button { border:0; padding:2px 4px; color:var(--accent); }
    nav b { font-weight:600; }
    .tools { margin-left:auto; display:flex; gap:6px; }
    .selection { display:flex; flex-wrap:wrap; align-items:center; gap:6px 10px; padding:6px 10px; border-bottom:1px solid var(--line); background:var(--accent-soft); }
    .selection[hidden] { display:none; }
    .viewport { overflow:auto; background:var(--panel); min-height:120px; overscroll-behavior:contain; touch-action:pan-x pan-y; }
    .viewport.grab { cursor:grabbing; }
    svg { display:block; user-select:none; }
    .block rect { fill:var(--bg); stroke:var(--wire); stroke-width:1.2; }
    .block.open rect { stroke-width:2.6; }
    .block.selected rect { stroke:var(--accent); stroke-width:2.6; }
    .block.port rect { fill:var(--hover); }
    .block { cursor:pointer; outline:none; }
    .block:focus-visible rect { stroke:var(--accent); stroke-dasharray:4 2; }
    text { fill:currentColor; font:11px system-ui; }
    .title { font-weight:600; font-size:12px; }
    .kind, .pin { fill:var(--muted); font-size:10px; }
    .wire { cursor:pointer; }
    .wire .hit { stroke:transparent; stroke-width:12; fill:none; }
    .wire .line { stroke:var(--wire); stroke-width:1.3; fill:none; }
    .wire:hover .line { stroke:var(--wire-hover); }
    .wire.probed .line { stroke:var(--accent); stroke-width:2; }
    .value { fill:var(--value); font-size:10px; font-variant-numeric:tabular-nums; }
    .stub { stroke:var(--wire); stroke-width:1.3; }
    .physical { stroke:var(--physical); stroke-width:1.4; fill:none; stroke-dasharray:5 3; }
    .junction { fill:var(--physical); }
    .group rect { fill:none; stroke:var(--group); stroke-width:1.2; stroke-dasharray:2 3; }
    .group text { fill:var(--group); font-size:10px; }
    .arrow { fill:var(--wire); }
  `);
  const frame = make('div', root, '', 'frame');
  const head = make('div', frame, '', 'head');
  const crumbs = make('nav', head);
  crumbs.id = 'crumbs';
  crumbs.setAttribute('aria-label', 'Diagram level');
  const tools = make('div', head, '', 'tools');
  const valuesButton = button('Values', tools, () => {
    showValues = !showValues;
    valuesButton.setAttribute('aria-pressed', String(showValues));
    render();
  });
  valuesButton.setAttribute('aria-pressed', 'true');
  valuesButton.setAttribute('aria-label', 'Show values on wires');
  button('−', tools, () => zoom(1 / 1.25)).setAttribute('aria-label', 'Zoom out');
  button('+', tools, () => zoom(1.25)).setAttribute('aria-label', 'Zoom in');
  button('Fit', tools, () => fit()).setAttribute('aria-label', 'Fit the diagram');
  const selection = make('div', frame, '', 'selection');
  selection.id = 'selection';
  selection.hidden = true;
  const viewport = make('div', frame, '', 'viewport');
  viewport.id = 'viewport';
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('role', 'group');
  viewport.append(svg);
  const hint = make(
    'div',
    frame,
    'Click a block to plot its outputs; double-click or Open to see inside. Click a wire to probe it. Drag or scroll to move; Ctrl + wheel or pinch to zoom.',
    'muted',
  );
  hint.style.padding = '6px 10px';
  let box = [0, 0, 1, 1];
  let scale = 1;

  const node = (tag: string, attrs: Record<string, string | number>, parent: Element) => {
    const result = document.createElementNS(SVG, tag);
    for (const [key, value] of Object.entries(attrs)) result.setAttribute(key, String(value));
    parent.append(result);
    return result;
  };
  const textNode = (value: string, attrs: Record<string, string | number>, parent: Element) => {
    const result = node('text', attrs, parent);
    result.textContent = value;
    return result;
  };
  const pins = (b: SystemDiagramBlock, side: 'in' | 'out') => {
    const list = side === 'in' ? b.inputs : b.outputs;
    const top = b.component ? 18 : 0;
    return list.map(
      (_, i) =>
        [
          side === 'in' ? b.x : b.x + b.w,
          b.y + top + ((b.h - top) * (i + 1)) / (list.length + 1),
        ] as const,
    );
  };
  const describe = (variable: string) => {
    const value = sampleSystem(recording, variable, clock.time() ?? 0);
    return value === null ? '' : formatValue(value, systemUnit(recording, variable));
  };

  const render = () => {
    svg.replaceChildren();
    const byId = new Map(model.blocks.map((b) => [b.id, b]));
    const defs = node('defs', {}, svg);
    const marker = node(
      'marker',
      {
        id: 'arrow',
        viewBox: '0 0 8 8',
        refX: 7,
        refY: 4,
        markerWidth: 7,
        markerHeight: 7,
        markerUnits: 'userSpaceOnUse',
        orient: 'auto',
      },
      defs,
    );
    node('path', { d: 'M0,0 L8,4 L0,8 z', class: 'arrow' }, marker);
    const bottom = Math.max(0, ...model.blocks.map((b) => b.y + b.h));
    const junctionBottom = Math.max(bottom, ...model.junctions.map((j) => j.y));
    model.groups.forEach((group, k) => {
      const g = node('g', { class: 'group', 'data-group': group.nodes.join(' ') }, svg);
      const what = `${group.kind}${group.elements.length ? `: ${group.elements.join(', ')}` : ''}`;
      node('title', {}, g).textContent = `${what} (nodes ${group.nodes.join(', ')})`;
      node('rect', { x: group.x, y: group.y, width: group.w, height: group.h, rx: 6 }, g);
      // Labels to the right of the outlines, one row each, so outlines that share lanes do not
      // hide each other's label.
      textNode(what, { x: group.x + group.w + 6, y: group.y + 10 + 12 * k }, g);
    });
    // Each node is a lane below the blocks, with a line down from each block on it.
    model.junctions.forEach((junction) => {
      const g = node('g', { 'data-node': junction.node }, svg);
      node('title', {}, g).textContent = `${junction.node} (${junction.domain})`;
      junction.blocks.forEach((id, i) => {
        const b = byId.get(id);
        if (!b) return;
        const x = junction.taps[i];
        node('path', { d: `M${x},${b.y + b.h} V${junction.y}`, class: 'physical' }, g);
        node('circle', { cx: x, cy: junction.y, r: 3, class: 'junction' }, g);
      });
      const xs = junction.taps;
      node(
        'path',
        { d: `M${Math.min(...xs)},${junction.y} H${Math.max(...xs)}`, class: 'physical' },
        g,
      );
      textNode(junction.node, { x: Math.max(...xs) + 6, y: junction.y + 3, class: 'kind' }, g);
    });
    let lane = 0;
    const lanes = new Map<string, number>();
    model.wires.forEach((w, n) => {
      const from = byId.get(w.from);
      const to = byId.get(w.to);
      if (!from || !to) return;
      const [x1, y1] = pins(from, 'out')[from.outputs.indexOf(w.variable)];
      const [x2, y2] = pins(to, 'in')[to.inputs.indexOf(w.variable)];
      let d: string;
      if (x2 > x1 + 14) {
        const mx = Math.round(
          x1 + Math.max(8, Math.min(x2 - x1 - 8, (x2 - x1) / 2 + ((n % 5) - 2) * 4)),
        );
        d = `M${x1},${y1} H${mx} V${y2} H${x2}`;
      } else {
        const key = `${w.from}\u0000${w.variable}`;
        let ly = lanes.get(key);
        if (ly === undefined) {
          ly = junctionBottom + 18 + 8 * (lane++ % 6);
          lanes.set(key, ly);
        }
        d = `M${x1},${y1} H${x1 + 10} V${ly} H${x2 - 12} V${y2} H${x2}`;
      }
      const g = node(
        'g',
        { class: 'wire', 'data-variable': w.variable, 'data-from': w.from, 'data-to': w.to },
        svg,
      );
      if (options.scopes?.probes.includes(w.variable)) g.classList.add('probed');
      node('title', {}, g).textContent =
        `${w.variable}${w.unit ? ` (${w.unit})` : ''}${recorded.has(w.variable) ? '' : ', not recorded'}: click to probe`;
      node('path', { d, class: 'hit' }, g);
      node('path', { d, class: 'line', 'marker-end': 'url(#arrow)' }, g);
      g.addEventListener('click', (event) => {
        event.stopPropagation();
        if (dragged) return;
        options.scopes?.probe(w.variable);
        options.onProbe?.(w.variable);
        render();
      });
    });
    const wired = new Set(
      model.wires.flatMap((w) => [`${w.from}>${w.variable}`, `${w.to}<${w.variable}`]),
    );
    for (const b of model.blocks) {
      pins(b, 'in').forEach(([x, y], i) => {
        if (!wired.has(`${b.id}<${b.inputs[i]}`))
          node('path', { d: `M${x - 12},${y} H${x}`, class: 'line stub' }, svg);
      });
      pins(b, 'out').forEach(([x, y], i) => {
        if (!wired.has(`${b.id}>${b.outputs[i]}`))
          node('path', { d: `M${x},${y} H${x + 12}`, class: 'line stub' }, svg);
      });
    }
    for (const b of model.blocks) {
      const port = ['inport', 'outport', 'physical'].includes(b.kind);
      const g = node('g', { class: 'block', 'data-id': b.id, tabindex: 0, role: 'button' }, svg);
      if (port) g.classList.add('port');
      if (b.children) g.classList.add('open');
      if (b.id === selected) g.classList.add('selected');
      g.setAttribute(
        'aria-label',
        `${b.label}, ${b.kind}${b.children ? ', has components inside' : ''}`,
      );
      node('title', {}, g).textContent =
        `${b.component ?? b.id.replace(/^[a-z]+:/, '')} (${b.kind})${b.children ? ': double-click to open' : ''}`;
      node('rect', { x: b.x, y: b.y, width: b.w, height: b.h, rx: port ? 9 : 4 }, g);
      const cx = b.x + b.w / 2;
      if (port) textNode(b.label, { x: cx, y: b.y + 14, 'text-anchor': 'middle' }, g);
      else if (b.component) {
        textNode(b.label, { x: cx, y: b.y + 14, 'text-anchor': 'middle', class: 'title' }, g);
        textNode(b.kind, { x: cx, y: b.y + b.h - 5, 'text-anchor': 'middle', class: 'kind' }, g);
      } else {
        textNode(b.label, { x: cx, y: b.y + b.h / 2 - 1, 'text-anchor': 'middle' }, g);
        textNode(
          b.kind,
          { x: cx, y: b.y + b.h / 2 + 11, 'text-anchor': 'middle', class: 'kind' },
          g,
        );
      }
      if (b.component) {
        pins(b, 'in').forEach(([x, y], i) => {
          textNode(
            shortName(b.inputs[i], b.component).split('.').pop() ?? '',
            { x: x + 4, y: y + 3, class: 'pin' },
            g,
          );
        });
        pins(b, 'out').forEach(([x, y], i) => {
          textNode(
            shortName(b.outputs[i], b.component).split('.').pop() ?? '',
            { x: x - 4, y: y + 3, class: 'pin', 'text-anchor': 'end' },
            g,
          );
        });
      }
      if (showValues)
        pins(b, 'out').forEach(([x, y], i) => {
          if (!recorded.has(b.outputs[i])) return;
          const value = textNode(
            describe(b.outputs[i]),
            { x: x + 4, y: y - 4, class: 'value' },
            svg,
          );
          value.dataset.value = b.outputs[i];
        });
      g.addEventListener('click', (event) => {
        event.stopPropagation();
        if (!dragged) select(b.id);
      });
      g.addEventListener('dblclick', (event) => {
        event.stopPropagation();
        if (b.children && b.component) open(b.component);
      });
      g.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' && b.children && b.component) open(b.component);
        if (event.key === ' ') {
          event.preventDefault();
          select(b.id);
        }
      });
    }
    const xs = [
      ...model.blocks.flatMap((b) => [b.x, b.x + b.w]),
      ...model.groups.map((g) => g.x),
      ...model.groups.map(
        (g) => g.x + g.w + 10 + (g.kind.length + g.elements.join(', ').length + 2) * 5.7,
      ),
      ...model.junctions.map((j) => Math.max(...j.taps) + 12 + j.node.length * 5.7),
    ];
    const ys = model.blocks.flatMap((b) => [b.y, b.y + b.h]);
    const maxY = Math.max(
      junctionBottom + (lane ? 18 + 8 * Math.min(lane, 6) : 0),
      ...ys,
      ...model.groups.map((g) => g.y + g.h + 12 * model.groups.length),
    );
    box = xs.length
      ? [
          Math.min(...xs) - 16,
          Math.min(...ys, ...model.groups.map((g) => g.y)) - 24,
          Math.max(...xs) - Math.min(...xs) + 96,
          maxY - Math.min(...ys, ...model.groups.map((g) => g.y)) + 40,
        ]
      : [0, 0, 300, 100];
    svg.setAttribute('viewBox', box.join(' '));
    size();
    svg.setAttribute('aria-label', `Block diagram: ${model.crumbs[model.crumbs.length - 1].label}`);
    renderCrumbs();
    renderSelection();
  };
  /** Sets the drawing's size in CSS px from the scale. */
  const size = () => {
    svg.setAttribute('width', String(Math.ceil(box[2] * scale)));
    svg.setAttribute('height', String(Math.ceil(box[3] * scale)));
  };
  const renderCrumbs = () => {
    crumbs.replaceChildren();
    model.crumbs.forEach((crumb, i) => {
      if (i) make('span', crumbs, '›', 'muted');
      if (i === model.crumbs.length - 1) make('b', crumbs, crumb.label);
      else button(crumb.label, crumbs, () => open(crumb.path)).dataset.path = crumb.path ?? '';
    });
  };
  const outputsOf = (b: SystemDiagramBlock) => {
    const component = b.component
      ? recording.metadata.components.find((c) => c.path === b.component)
      : undefined;
    const fromPorts = component?.ports?.filter((p) => p.dir === 'out').map((p) => p.var) ?? [];
    let list = [...new Set([...b.outputs, ...fromPorts])].filter((v) => recorded.has(v));
    // A block with no recorded outputs, such as a physical element, plots its recorded inputs
    // and the across variables of its physical ports.
    if (!list.length) {
      const physical =
        component?.ports?.filter((p) => p.dir === 'physical').map((p) => p.var) ?? [];
      list = [...new Set([...b.inputs, ...physical])].filter((v) => recorded.has(v));
    }
    if (!list.length && b.component) {
      const prefix = `${b.component}.`;
      list = recording.metadata.variables
        .filter(
          (v) =>
            (v.component === b.component || v.component?.startsWith(prefix)) && recorded.has(v.id),
        )
        .map((v) => v.id)
        .slice(0, 6);
    }
    if (!list.length) {
      const entity = b.id.replace(/^[a-z]+:/, '');
      list = [...recorded].filter((v) => v === entity || v.startsWith(`${entity}.`)).slice(0, 6);
    }
    return list;
  };
  const renderSelection = () => {
    const b = model.blocks.find((block) => block.id === selected);
    selection.hidden = !b;
    selection.replaceChildren();
    if (!b) return;
    make('b', selection, b.label);
    make('span', selection, b.component ?? b.kind, 'muted');
    if (b.children && b.component) {
      const component = b.component;
      button('Open', selection, () => open(component)).id = 'open';
    }
    const outputs = outputsOf(b);
    make(
      'span',
      selection,
      outputs.length
        ? `Plotting ${outputs.length} variable${outputs.length > 1 ? 's' : ''}`
        : 'Nothing recorded to plot',
      'muted',
    );
  };
  function select(id: string | null) {
    selected = selected === id ? null : id;
    const b = model.blocks.find((block) => block.id === selected) ?? null;
    if (!b) selected = null;
    if (options.scopes) {
      if (b) {
        const byKind = new Map<string, string[]>();
        for (const v of outputsOf(b)) {
          const kind = unitKind(systemUnit(recording, v));
          byKind.set(kind, [...(byKind.get(kind) ?? []), v]);
        }
        const views: SystemScopeView[] = [...byKind.values()].map((variables) => {
          const unit = systemUnit(recording, variables[0]);
          return {
            title: `${b.label}${byKind.size > 1 ? ` (${unit || 'no unit'})` : ''}`,
            variables,
            unit: unit || null,
          };
        });
        options.scopes.show(views.length ? views : null);
      } else options.scopes.show(null);
    }
    options.onSelect?.(b);
    render();
  }
  function open(next: string | null) {
    path = next;
    selected = null;
    model = systemDiagramModel(recording, path, options);
    render();
    fit();
  }
  /** The width available, in CSS px. */
  const available = () => viewport.clientWidth || container.clientWidth || 600;
  function fit() {
    scale = Math.max(minScale, Math.min(1.4, available() / box[2]));
    size();
    viewport.style.height = `${Math.round(Math.max(120, Math.min(maxHeight, box[3] * scale + 2)))}px`;
    viewport.scrollLeft = 0;
    viewport.scrollTop = 0;
  }
  /** Zooms by `factor` keeping the point at viewport offset (`ox`, `oy`) in place. */
  function zoom(factor: number, ox = viewport.clientWidth / 2, oy = viewport.clientHeight / 2) {
    // Zooming out may go below the minimum text size, down to the whole level in view.
    const whole = Math.min(available() / box[2], maxHeight / box[3]);
    const next = Math.max(Math.min(minScale, whole), Math.min(3, scale * factor));
    const k = next / scale;
    const x = viewport.scrollLeft + ox;
    const y = viewport.scrollTop + oy;
    scale = next;
    size();
    viewport.scrollLeft = x * k - ox;
    viewport.scrollTop = y * k - oy;
  }
  const updateValues = () => {
    for (const text of svg.querySelectorAll<SVGTextElement>('text[data-value]')) {
      const value = describe(text.dataset.value ?? '');
      if (text.textContent !== value) text.textContent = value;
    }
  };
  let queued = false;
  const unsubscribe = clock.subscribe(() => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      updateValues();
    });
  });

  let drag: { x: number; y: number; left: number; top: number } | null = null;
  let dragged = false;
  viewport.addEventListener(
    'wheel',
    (event) => {
      // Plain wheel scrolls; Ctrl or ⌘ (and a trackpad pinch, which sets ctrlKey) zooms.
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      const rect = viewport.getBoundingClientRect();
      zoom(event.deltaY > 0 ? 1 / 1.15 : 1.15, event.clientX - rect.left, event.clientY - rect.top);
    },
    { passive: false },
  );
  viewport.addEventListener('pointerdown', (event) => {
    dragged = false;
    // Touch scrolls natively; a mouse or pen drags.
    if (event.pointerType === 'touch') return;
    drag = {
      x: event.clientX,
      y: event.clientY,
      left: viewport.scrollLeft,
      top: viewport.scrollTop,
    };
  });
  viewport.addEventListener('pointermove', (event) => {
    if (!drag) return;
    if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) > 4) {
      if (!dragged) {
        viewport.setPointerCapture?.(event.pointerId);
        viewport.classList.add('grab');
      }
      dragged = true;
    }
    if (!dragged) return;
    viewport.scrollLeft = drag.left - (event.clientX - drag.x);
    viewport.scrollTop = drag.top - (event.clientY - drag.y);
  });
  const end = () => {
    drag = null;
    viewport.classList.remove('grab');
    setTimeout(() => {
      dragged = false;
    }, 0);
  };
  viewport.addEventListener('pointerup', end);
  viewport.addEventListener('pointercancel', end);
  svg.addEventListener('click', () => {
    if (!dragged && selected) select(null);
  });
  svg.addEventListener('dblclick', (event) => {
    if (!(event.target as Element).closest('.block')) fit();
  });

  container.append(element);
  const theme = followTheme(element, options.theme);
  render();
  fit();
  // Fit again once the container has a width, if it had none at first.
  let fitted = viewport.clientWidth > 0;
  const observer =
    typeof ResizeObserver === 'undefined'
      ? undefined
      : new ResizeObserver(() => {
          if (!fitted && viewport.clientWidth > 0) {
            fitted = true;
            fit();
          }
        });
  observer?.observe(viewport);
  return {
    element,
    get path() {
      return path;
    },
    get model() {
      return model;
    },
    get scale() {
      return scale;
    },
    open,
    select: (id) => {
      if (id !== selected) select(id);
    },
    fit,
    zoom: (factor) => zoom(factor),
    setTheme: (next) => theme.set(next),
    dispose() {
      unsubscribe();
      theme.stop();
      observer?.disconnect();
      element.remove();
    },
  };
}
