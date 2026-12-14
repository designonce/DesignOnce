// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// System-model recordings from golf_simulation's `SystemRun.export`: reading, sampling, moving
// parts from recorded variables, point traces, and playback.

import { invalid } from '../core/errors.ts';
import type { Point3, Shape, ShapeStyle } from '../core/shapes.ts';
import { isTransfer } from '../transfer/read.ts';
import type { Model } from './model.ts';
import { PlaybackClock, rotationDegrees, transferBytes } from './playback.ts';
import { decodeSystemColumn } from './system-column.ts';
import { SYSTEM_TRACE_COLOURS } from './system-theme.ts';
import type { Viewer } from './viewer.ts';

type Triple = [number, number, number];
type Quaternion = [number, number, number, number];

/** The columns of a decimated series segment, one entry per recording interval. */
export const SYSTEM_SEGMENT_FIELDS = ['min', 'max', 'last', 'min_step', 'max_step'] as const;
/**
 * Consecutive recording intervals of a decimated series: entry `k` of each column is interval
 * `start + k`, which covers `[(start + k)·interval, (start + k + 1)·interval)`. `last` is the value
 * at the interval's last sample. The minimum's time is `(start + k)·interval + min_step[k]·timestep`,
 * and the maximum's likewise.
 */
export type SystemSegment = { start: number } & Record<
  (typeof SYSTEM_SEGMENT_FIELDS)[number],
  Float64Array
>;
/** A decimated series: runs of consecutive intervals; a new segment starts after a gap. */
export type SystemSeries = { id: string; unit: string; segments: SystemSegment[] };
export type SystemFullRateSeries = { id: string; unit: string; values: Float64Array };
export type SystemEventAction = {
  action: string;
  target?: string;
  value?: number;
  message?: string;
  queued_for?: number;
  queued_as?: string;
};
export type SystemEventRecord = {
  time: number;
  id: string;
  scheduled_by?: string;
  actions: SystemEventAction[];
};
export type SystemDigests = { model: string; parameters: string };
export type SystemRecordingData = {
  /** The length of a recording interval of the decimated series, in s. */
  interval: number;
  /** The run's timestep, in s: the unit of the segments' `min_step` and `max_step`. */
  timestep: number;
  /** The run's time at export, in s: where the final interval's span and its `last` end. */
  end_time: number;
  series: SystemSeries[];
  full_rate_times: Float64Array;
  full_rate: SystemFullRateSeries[];
  /**
   * The time spans in which the full-rate samples count, from the file's `full_rate_windows`;
   * without it (or with none), the whole span of `full_rate_times`.
   */
  full_rate_windows: [number, number][];
  events: SystemEventRecord[];
  complete: boolean;
  digests?: SystemDigests;
};
export type SystemPort = { name: string; var: string; dir: 'in' | 'out' | 'physical' };
export type SystemComponent = {
  path: string;
  kind: string;
  label?: string | null;
  parent?: string | null;
  source?: string | null;
  ports?: SystemPort[];
};
export type SystemVariable = {
  id: string;
  kind: string;
  unit: string;
  owner: string;
  component: string | null;
  source?: string | null;
  expression?: string | null;
  stage?: string | null;
  readers: string[];
};
export type SystemParameter = {
  id: string;
  unit: string;
  value: number;
  change?: string;
  component?: string | null;
  provenance?: string | null;
};
export type SystemNode = { id: string; domain: string; reference: boolean };
export type SystemTerm = { node: string; ratio: string; reaction: boolean };
export type SystemElement = {
  id: string;
  kind: string;
  component: string | null;
  terms: SystemTerm[];
};
export type SystemEventDefinition = {
  id: string;
  guard: string;
  direction?: string;
  hysteresis?: number;
  priority?: number;
};
export type SystemMonitorDefinition = {
  id: string;
  kind: string;
  unit: string;
  expression: string;
};
/** A constraint group: nodes joined by transformers, or by a lock while it is engaged. */
export type SystemGroup = {
  kind: string;
  members: string[];
  elements: string[];
  [field: string]: unknown;
};
export type SystemMetadata = {
  crate_version?: string;
  name: string;
  settings?: Record<string, unknown>;
  digests?: SystemDigests;
  components: SystemComponent[];
  variables: SystemVariable[];
  parameters: SystemParameter[];
  nodes: SystemNode[];
  elements: SystemElement[];
  events: SystemEventDefinition[];
  monitors: SystemMonitorDefinition[];
  groups: SystemGroup[];
};
export type SystemMonitorResult = {
  id: string;
  kind: string;
  unit: string;
  value: number | null;
  time: number | null;
  times?: number[];
  complete: boolean;
};
export type SystemMotion = {
  variable: string;
  kind: 'translate' | 'rotate';
  /** A unit vector in the parent body's frame. */
  axis: Triple;
  /** Rotations: a point on the axis, in mm. */
  origin_mm?: Triple;
  /** Variable value, in its unit, to mm or rad. */
  scale: number;
  /** Subtracted from the value before scaling. */
  offset: number;
};
export type SystemBody = { part: string; parent: string | null; motions: SystemMotion[] };
/** A part's geometry: base64 transfer text in the file, or a URL relative to the recording. */
export type SystemPart = { name: string; transfer?: string; transfer_url?: string };
export type SystemScopeSeries = {
  variable: string;
  label?: string;
  style?: 'solid' | 'dashed';
  /**
   * Any CSS colour, such as `teal`, `light-dark(darkred, orange)` or `var(--series-2)` (a
   * theme token, `--system-<name>` on the page, or another property the page sets). It is
   * resolved inside the component, so `light-dark()` follows the component's theme.
   */
  colour?: string;
};
/** A horizontal line on a scope, in the scope's unit. */
export type SystemScopeLimit = { value: number; label?: string };
/**
 * A scope: `series` (or plain `variables`) against time, on an axis in `unit` (by default the
 * first variable's), with optional limit lines.
 */
export type SystemScopeView = {
  title: string;
  variables?: string[];
  series?: SystemScopeSeries[];
  unit?: string | null;
  limits?: SystemScopeLimit[];
};
export type SystemMeasureView = {
  label: string;
  monitor: string;
  limit: number | null;
  sense: 'max' | 'min' | null;
};
/** The path of a point fixed in a part's body, drawn in 3D up to the playback time. */
export type SystemTraceView = { part: string; point_mm: Triple; label?: string };
/**
 * Motions whose values a slider scales, such as small deflections: at factor k a motion shows
 * `about + (value − about) · k`, then applies its own offset and scale. `about` is in each
 * motion's variable unit (0 when the file does not give it).
 */
export type SystemExaggeration = {
  label: string;
  motions: [string, number][];
  factor: number;
  about: number;
};
export type SystemViews = {
  scopes: SystemScopeView[];
  measures: SystemMeasureView[];
  traces: SystemTraceView[];
  exaggeration: SystemExaggeration[];
};
export type SystemRecording = {
  format: 'golf-system-recording';
  version: 1 | 2;
  metadata: SystemMetadata;
  recording: SystemRecordingData;
  monitors: SystemMonitorResult[];
  energy: Record<string, unknown> | null;
  parts: SystemPart[];
  bodies: SystemBody[];
  views: SystemViews;
};

/** A numeric column as a plain list, as JSON gives it, or one the reader already copied. */
export type SystemColumnList = number[] | Float64Array;
/**
 * A block of a version 2 compact column, 1 to 1024 numbers: the numbers as a list, `count` copies
 * of `value`, or the integers `first`, `first + deltas[0]`, `first + deltas[0] + deltas[1]`, ...
 * each times 10 to the power `exponent`.
 */
export type SystemColumnBlock =
  | number[]
  | { count: number; value: number }
  | { exponent: number; first: number; deltas: number[] };
/** A version 2 compact column: its blocks' numbers, in order. */
export type SystemColumnBlocks = { blocks: SystemColumnBlock[] };
/** A numeric column as `readSystemRecording` takes it. Only version 2 takes `blocks`. */
export type SystemColumnInput = SystemColumnList | SystemColumnBlocks;
/** A decimated series segment as `readSystemRecording` takes it. */
export type SystemSegmentInput<Column extends SystemColumnInput = SystemColumnInput> = {
  start: number;
} & Record<(typeof SYSTEM_SEGMENT_FIELDS)[number], Column>;
/** A recording of the given version whose numeric columns are of type `Column`. */
type SystemRecordingInputOf<Version extends 1 | 2, Column extends SystemColumnInput> = Omit<
  SystemRecording,
  'version' | 'metadata' | 'recording' | 'monitors' | 'energy' | 'parts' | 'bodies' | 'views'
> & {
  version: Version;
  metadata: Omit<SystemMetadata, 'parameters' | 'groups'> &
    Partial<Pick<SystemMetadata, 'parameters' | 'groups'>>;
  recording: Omit<
    SystemRecordingData,
    'series' | 'full_rate_times' | 'full_rate' | 'full_rate_windows'
  > & {
    series: (Omit<SystemSeries, 'segments'> & { segments: SystemSegmentInput<Column>[] })[];
    full_rate_times?: Column;
    full_rate: (Omit<SystemFullRateSeries, 'values'> & { values: Column })[];
    full_rate_windows?: [number, number][];
  };
  monitors?: SystemMonitorResult[];
  energy?: Record<string, unknown> | null;
  parts?: SystemPart[];
  bodies?: (Omit<SystemBody, 'motions'> & {
    motions: (Omit<SystemMotion, 'offset'> & { offset?: number })[];
  })[];
  views?: Partial<SystemViews>;
};
/**
 * A recording as `readSystemRecording` takes it, such as parsed JSON: version 1 with plain lists
 * for columns, or version 2 with plain lists or compact `blocks` columns (the exporter's default).
 * Fields the reader fills in may be left out. A `SystemRecording` is one too. The reader still
 * checks every field, so it takes any value; this type describes what it accepts.
 */
export type SystemRecordingInput =
  | SystemRecordingInputOf<1, SystemColumnList>
  | SystemRecordingInputOf<2, SystemColumnInput>;

/** A part's placement: `p' = R·p + position`, with R the rotation. */
export type SystemPose = { position_mm: Triple; rotation_xyzw: Quaternion };

const isObject = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === 'object' && !Array.isArray(value);
const finite = (value: unknown): value is number =>
  typeof value === 'number' && Number.isFinite(value);
const text = (value: unknown): value is string => typeof value === 'string';
const optionalText = (value: unknown) => value == null || typeof value === 'string';
const vector = (value: unknown, size: number): value is number[] =>
  Array.isArray(value) && value.length === size && value.every(finite);
const numbers = (value: unknown): value is ArrayLike<number> =>
  Array.isArray(value) || value instanceof Float64Array;

/** What a colour in a recording may be: CSS colour text, checked by the browser when used. */
const cssColour = (value: unknown) =>
  typeof value === 'string' && /^[^;{}]*[^;{}\s][^;{}]*$/.test(value);

/** Recordings `readSystemRecording` returned, which `SystemPlayback` need not check again. */
const checked = new WeakSet<object>();
const isChecked = (recording: SystemRecordingInput): recording is SystemRecording =>
  checked.has(recording);

/**
 * Validates a version 1 or 2 system recording and returns a copy with optional fields filled in
 * (`bodies`, `views` and its lists, `metadata.groups`, motion `offset`, scope `series`,
 * `variables` and `limits`). Series columns become `Float64Array`s. Unknown fields are kept.
 * The error names the first field that is wrong. `SystemRecordingInput` describes what it accepts.
 */
export function readSystemRecording(input: unknown): SystemRecording {
  const failure = (where: string, problem: string): Error =>
    invalid('system', `${where} ${problem}`);
  const fail = (where: string, problem: string): never => {
    throw failure(where, problem);
  };
  if (!isObject(input)) return fail('recording', 'is not an object');
  if (input.format !== 'golf-system-recording') fail('format', 'is not "golf-system-recording"');
  if (input.version !== 1 && input.version !== 2) fail('version', 'is not 1 or 2');
  // The small parts are cloned; the series are copied into typed arrays as they are checked.
  const value: Record<string, unknown> = { ...input };
  for (const key of ['metadata', 'monitors', 'energy', 'parts', 'bodies', 'views'])
    if (value[key] !== undefined) value[key] = structuredClone(value[key]);
  const list = (owner: Record<string, unknown>, key: string, where: string) => {
    const items = owner[key];
    if (!Array.isArray(items)) return fail(where, 'is not a list');
    return items as unknown[];
  };
  const unique = (seen: Set<string>, id: unknown, where: string) => {
    if (!text(id) || !id) fail(where, 'needs a non-empty string id');
    if (seen.has(id as string)) fail(where, `repeats the id "${id}"`);
    seen.add(id as string);
  };
  /** A copy of a list of finite numbers, of `length` if given. */
  const column = (source: unknown, where: string, length?: number): Float64Array => {
    if (input.version === 2 && isObject(source) && 'blocks' in source) {
      const decoded = decodeSystemColumn(source, where);
      if (length !== undefined && decoded.length !== length)
        fail(where, `has ${decoded.length} entries, not ${length}`);
      return decoded;
    }
    if (!numbers(source)) return fail(where, 'is not a list of numbers');
    if (length !== undefined && source.length !== length)
      fail(where, `has ${source.length} entries, not ${length}`);
    const out = new Float64Array(source.length);
    for (let i = 0; i < source.length; i++) {
      const x = source[i];
      if (typeof x !== 'number' || !Number.isFinite(x)) fail(`${where}[${i}]`, 'is not finite');
      out[i] = x;
    }
    return out;
  };

  const metadata = value.metadata;
  if (!isObject(metadata)) throw failure('metadata', 'is not an object');
  if (!text(metadata.name)) fail('metadata.name', 'is not a string');
  const components = new Set<string>();
  const componentList = list(metadata, 'components', 'metadata.components');
  componentList.forEach((component, i) => {
    const where = `metadata.components[${i}]`;
    if (!isObject(component)) throw failure(where, 'is not an object');
    unique(components, component.path, `${where}.path`);
    if (!text(component.kind)) fail(`${where}.kind`, 'is not a string');
    if (!optionalText(component.label) || !optionalText(component.parent))
      fail(where, 'has a label or parent that is not a string');
    if (component.ports !== undefined)
      list(component, 'ports', `${where}.ports`).forEach((port, j) => {
        if (
          !isObject(port) ||
          !text(port.name) ||
          !text(port.var) ||
          !['in', 'out', 'physical'].includes(port.dir as string)
        )
          fail(`${where}.ports[${j}]`, 'needs a name, a variable and dir in, out or physical');
      });
  });
  componentList.forEach((component, i) => {
    const parent = (component as SystemComponent).parent;
    if (parent != null && !components.has(parent))
      fail(`metadata.components[${i}].parent`, `names no component: "${parent}"`);
  });
  const variables = new Set<string>();
  list(metadata, 'variables', 'metadata.variables').forEach((variable, i) => {
    const where = `metadata.variables[${i}]`;
    if (!isObject(variable)) throw failure(where, 'is not an object');
    unique(variables, variable.id, `${where}.id`);
    if (!text(variable.kind) || !text(variable.unit)) fail(where, 'needs a kind and a unit');
    if (!optionalText(variable.component)) fail(`${where}.component`, 'is not a string');
    const readers = variable.readers;
    if (!Array.isArray(readers) || !readers.every(text))
      fail(`${where}.readers`, 'is not a list of ids');
  });
  if (metadata.parameters === undefined) metadata.parameters = [];
  list(metadata, 'parameters', 'metadata.parameters').forEach((parameter, i) => {
    if (!isObject(parameter) || !text(parameter.id) || !finite(parameter.value))
      fail(`metadata.parameters[${i}]`, 'needs an id and a finite value');
  });
  const nodes = new Set<string>();
  list(metadata, 'nodes', 'metadata.nodes').forEach((node, i) => {
    const where = `metadata.nodes[${i}]`;
    if (!isObject(node)) throw failure(where, 'is not an object');
    unique(nodes, node.id, `${where}.id`);
    if (!text(node.domain)) fail(`${where}.domain`, 'is not a string');
    if (node.reference !== undefined && typeof node.reference !== 'boolean')
      fail(`${where}.reference`, 'is not true or false');
    node.reference = node.reference === true;
  });
  const elements = new Set<string>();
  list(metadata, 'elements', 'metadata.elements').forEach((element, i) => {
    const where = `metadata.elements[${i}]`;
    if (!isObject(element)) throw failure(where, 'is not an object');
    unique(elements, element.id, `${where}.id`);
    if (!text(element.kind)) fail(`${where}.kind`, 'is not a string');
    if (!optionalText(element.component)) fail(`${where}.component`, 'is not a string');
    element.component ??= null;
    list(element, 'terms', `${where}.terms`).forEach((term, j) => {
      if (!isObject(term) || !text(term.node) || !nodes.has(term.node))
        fail(`${where}.terms[${j}]`, 'names no node');
    });
  });
  for (const key of ['events', 'monitors'] as const)
    list(metadata, key, `metadata.${key}`).forEach((item, i) => {
      if (!isObject(item) || !text(item.id)) fail(`metadata.${key}[${i}]`, 'needs an id');
    });
  if (metadata.groups === undefined) metadata.groups = [];
  list(metadata, 'groups', 'metadata.groups').forEach((group, i) => {
    if (!isObject(group) || !Array.isArray(group.members) || !group.members.every(text))
      fail(`metadata.groups[${i}]`, 'needs a list of members');
    const g = group as Record<string, unknown>;
    g.kind = text(g.kind) ? g.kind : 'group';
    g.elements ??= [];
    if (!Array.isArray(g.elements) || !g.elements.every(text))
      fail(`metadata.groups[${i}].elements`, 'is not a list of ids');
  });

  if (!isObject(input.recording)) return fail('recording', 'is not an object');
  const recording: Record<string, unknown> = { ...input.recording };
  value.recording = recording;
  if (!finite(recording.interval) || recording.interval <= 0)
    fail('recording.interval', 'is not a positive number');
  if (!finite(recording.timestep) || recording.timestep <= 0)
    fail('recording.timestep', 'is not a positive number');
  if (!finite(recording.end_time) || recording.end_time < 0)
    fail('recording.end_time', 'is not a number of seconds, 0 or more');
  const recorded = new Set<string>();
  recording.series = list(recording, 'series', 'recording.series').map((series, i) => {
    const where = `recording.series[${i}]`;
    if (!isObject(series)) throw failure(where, 'is not an object');
    unique(recorded, series.id, `${where}.id`);
    if (!text(series.unit)) fail(`${where}.unit`, 'is not a string');
    if (series.segments === undefined && (series.first !== undefined || series.intervals))
      fail(where, 'is in an older layout without segments; export the recording again');
    let next = 0;
    const segments = list(series, 'segments', `${where}.segments`).map((segment, j) => {
      const at = `${where}.segments[${j}]`;
      if (!isObject(segment)) throw failure(at, 'is not an object');
      const start = segment.start;
      if (!Number.isInteger(start) || (start as number) < next)
        fail(`${at}.start`, 'is not a whole number after the segment before');
      const last = column(segment.last, `${at}.last`);
      const length = last.length;
      if (!length) fail(`${at}.last`, 'is not a non-empty list of numbers');
      const out: Record<string, unknown> = { start };
      for (const field of SYSTEM_SEGMENT_FIELDS)
        out[field] = field === 'last' ? last : column(segment[field], `${at}.${field}`, length);
      const { min, max, min_step, max_step } = out as SystemSegment;
      for (let k = 0; k < length; k++) {
        if (min[k] > max[k]) fail(`${at} interval ${k}`, 'has min above max');
        if (!Number.isInteger(min_step[k]) || min_step[k] < 0)
          fail(`${at}.min_step[${k}]`, 'is not a whole number of steps');
        if (!Number.isInteger(max_step[k]) || max_step[k] < 0)
          fail(`${at}.max_step[${k}]`, 'is not a whole number of steps');
      }
      next = (start as number) + length;
      return out;
    });
    return { ...series, segments };
  });
  const times = column(
    recording.full_rate_times ?? [],
    'recording.full_rate_times',
  ) as Float64Array;
  for (let i = 1; i < times.length; i++)
    if (times[i] < times[i - 1])
      fail(`recording.full_rate_times[${i}]`, 'is not a finite time after the one before');
  recording.full_rate_times = times;
  recording.full_rate = list(recording, 'full_rate', 'recording.full_rate').map((series, i) => {
    const where = `recording.full_rate[${i}]`;
    if (!isObject(series)) throw failure(where, 'is not an object');
    // A variable may also have a decimated series; sampling prefers the full-rate one.
    if (!text(series.id) || !series.id) fail(`${where}.id`, 'is not a string');
    if (!text(series.unit)) fail(`${where}.unit`, 'is not a string');
    recorded.add(series.id as string);
    return { ...series, values: column(series.values, `${where}.values`, times.length) };
  });
  // Full-rate samples count only inside their windows; none listed means the whole run.
  const windows =
    recording.full_rate_windows === undefined
      ? []
      : list(recording, 'full_rate_windows', 'recording.full_rate_windows').map((window, i) => {
          if (!vector(window, 2) || window[1] < window[0])
            fail(`recording.full_rate_windows[${i}]`, 'is not a [start, end] pair');
          return [...(window as number[])] as [number, number];
        });
  windows.sort((a, b) => a[0] - b[0]);
  recording.full_rate_windows =
    windows.length || !times.length ? windows : [[times[0], times[times.length - 1]]];
  recording.events = structuredClone(list(recording, 'events', 'recording.events'));
  (recording.events as unknown[]).forEach((event, i) => {
    const where = `recording.events[${i}]`;
    if (!isObject(event) || !finite(event.time) || !text(event.id))
      throw failure(where, 'needs a finite time and an id');
    list(event, 'actions', `${where}.actions`).forEach((action, j) => {
      if (!isObject(action) || !text(action.action))
        fail(`${where}.actions[${j}]`, 'needs an action name');
    });
    if (!optionalText(event.scheduled_by)) fail(`${where}.scheduled_by`, 'is not a string');
  });
  if (typeof recording.complete !== 'boolean') fail('recording.complete', 'is not true or false');

  if (value.monitors === undefined) value.monitors = [];
  list(value, 'monitors', 'monitors').forEach((monitor, i) => {
    const where = `monitors[${i}]`;
    if (!isObject(monitor) || !text(monitor.id)) throw failure(where, 'needs an id');
    if (monitor.value != null && !finite(monitor.value)) fail(`${where}.value`, 'is not finite');
    if (monitor.time != null && !finite(monitor.time)) fail(`${where}.time`, 'is not finite');
    if (
      monitor.times !== undefined &&
      (!Array.isArray(monitor.times) || !monitor.times.every(finite))
    )
      fail(`${where}.times`, 'is not a list of times');
    monitor.value ??= null;
    monitor.time ??= null;
    if (!text(monitor.unit)) monitor.unit = '';
  });
  value.energy ??= null;
  if (value.energy !== null && !isObject(value.energy)) fail('energy', 'is not an object');

  if (value.parts === undefined) value.parts = [];
  const parts = new Set<string>();
  list(value, 'parts', 'parts').forEach((part, i) => {
    if (!isObject(part)) throw failure(`parts[${i}]`, 'is not an object');
    unique(parts, part.name, `parts[${i}].name`);
    const inline = part.transfer !== undefined;
    const linked = part.transfer_url !== undefined;
    if (inline === linked) fail(`parts[${i}]`, 'needs exactly one of transfer and transfer_url');
    if (inline && (!text(part.transfer) || !part.transfer))
      fail(`parts[${i}].transfer`, 'is empty');
    if (linked && (!text(part.transfer_url) || !part.transfer_url))
      fail(`parts[${i}].transfer_url`, 'is empty');
  });
  if (value.bodies === undefined) value.bodies = [];
  const bodies = new Map<string, string | null>();
  const motionCounts = new Map<string, number>();
  const bodyList = list(value, 'bodies', 'bodies');
  bodyList.forEach((body, i) => {
    const where = `bodies[${i}]`;
    if (!isObject(body)) throw failure(where, 'is not an object');
    if (!text(body.part) || !parts.has(body.part)) fail(`${where}.part`, 'names no part');
    if (bodies.has(body.part as string)) fail(`${where}.part`, `repeats "${body.part}"`);
    if (!optionalText(body.parent)) fail(`${where}.parent`, 'is not a string');
    body.parent ??= null;
    bodies.set(body.part as string, body.parent as string | null);
    const motions = list(body, 'motions', `${where}.motions`);
    motionCounts.set(body.part as string, motions.length);
    motions.forEach((motion, j) => {
      const at = `${where}.motions[${j}]`;
      if (!isObject(motion)) throw failure(at, 'is not an object');
      if (!text(motion.variable) || !recorded.has(motion.variable))
        fail(`${at}.variable`, `is not a recorded variable: "${motion.variable}"`);
      if (motion.kind !== 'translate' && motion.kind !== 'rotate')
        fail(`${at}.kind`, 'is not translate or rotate');
      if (!vector(motion.axis, 3) || Math.abs(Math.hypot(...motion.axis) - 1) > 1e-6)
        fail(`${at}.axis`, 'is not a unit vector');
      if (motion.kind === 'rotate') {
        motion.origin_mm ??= [0, 0, 0];
        if (!vector(motion.origin_mm, 3)) fail(`${at}.origin_mm`, 'is not a point');
      }
      if (!finite(motion.scale)) fail(`${at}.scale`, 'is not a finite number');
      motion.offset ??= 0;
      if (!finite(motion.offset)) fail(`${at}.offset`, 'is not a finite number');
    });
  });
  for (const [part, parent] of bodies) {
    const seen = new Set([part]);
    let next = parent;
    while (next !== null) {
      if (!bodies.has(next)) fail('bodies', `"${part}" has a parent with no body: "${next}"`);
      if (seen.has(next)) fail('bodies', `"${part}" is its own ancestor`);
      seen.add(next);
      next = bodies.get(next) ?? null;
    }
  }
  value.views ??= {};
  const views = value.views as Record<string, unknown>;
  if (!isObject(views)) return fail('views', 'is not an object');
  for (const key of ['scopes', 'measures', 'traces', 'exaggeration']) views[key] ??= [];
  list(views, 'scopes', 'views.scopes').forEach((scope, i) => {
    const where = `views.scopes[${i}]`;
    if (!isObject(scope) || !text(scope.title) || !optionalText(scope.unit))
      throw failure(where, 'needs a title and a list of variables or series');
    const hasSeries =
      Array.isArray(scope.series) &&
      (scope.series.length > 0 || !Array.isArray(scope.variables) || !scope.variables.length);
    if (scope.series !== undefined && (hasSeries || !Array.isArray(scope.series))) {
      list(scope, 'series', `${where}.series`).forEach((series, j) => {
        const at = `${where}.series[${j}]`;
        if (!isObject(series) || !text(series.variable)) fail(at, 'needs a variable');
        const s = series as Record<string, unknown>;
        if (!optionalText(s.label)) fail(`${at}.label`, 'is not a string');
        if (s.colour != null && !cssColour(s.colour))
          fail(`${at}.colour`, 'is not a CSS colour: a non-empty string without ; { or }');
        if (s.style != null && s.style !== 'solid' && s.style !== 'dashed')
          fail(`${at}.style`, 'is not solid or dashed');
      });
      scope.variables = (scope.series as SystemScopeSeries[]).map((s) => s.variable);
    } else {
      if (!Array.isArray(scope.variables) || !scope.variables.every(text))
        fail(where, 'needs a title and a list of variables or series');
      scope.series = (scope.variables as string[]).map((variable) => ({ variable }));
    }
    scope.limits ??= [];
    list(scope, 'limits', `${where}.limits`).forEach((limit, j) => {
      if (!isObject(limit) || !finite(limit.value) || !optionalText(limit.label))
        fail(`${where}.limits[${j}]`, 'needs a finite value');
    });
    scope.unit ??= null;
  });
  list(views, 'measures', 'views.measures').forEach((measure, i) => {
    if (!isObject(measure) || !text(measure.label) || !text(measure.monitor))
      throw failure(`views.measures[${i}]`, 'needs a label and a monitor');
    if (measure.limit != null && !finite(measure.limit))
      fail(`views.measures[${i}].limit`, 'is not finite');
    if (measure.sense != null && measure.sense !== 'max' && measure.sense !== 'min')
      fail(`views.measures[${i}].sense`, 'is not max or min');
    measure.limit ??= null;
    measure.sense ??= null;
  });
  list(views, 'traces', 'views.traces').forEach((trace, i) => {
    const where = `views.traces[${i}]`;
    if (!isObject(trace)) throw failure(where, 'is not an object');
    if (!text(trace.part) || !parts.has(trace.part)) fail(`${where}.part`, 'names no part');
    if (!vector(trace.point_mm, 3)) fail(`${where}.point_mm`, 'is not a point');
    if (!optionalText(trace.label)) fail(`${where}.label`, 'is not a string');
  });
  list(views, 'exaggeration', 'views.exaggeration').forEach((entry, i) => {
    const where = `views.exaggeration[${i}]`;
    if (!isObject(entry) || !text(entry.label)) throw failure(where, 'needs a label');
    if (!finite(entry.factor) || entry.factor <= 0)
      fail(`${where}.factor`, 'is not a positive number');
    entry.about ??= 0;
    if (!finite(entry.about)) fail(`${where}.about`, 'is not a finite number');
    list(entry, 'motions', `${where}.motions`).forEach((motion, j) => {
      const at = `${where}.motions[${j}]`;
      if (!Array.isArray(motion) || motion.length !== 2 || !text(motion[0]))
        fail(at, 'is not a [body part, motion index] pair');
      const count = motionCounts.get((motion as [string, number])[0]);
      if (count === undefined) fail(at, `names no body: "${(motion as unknown[])[0]}"`);
      const index = (motion as unknown[])[1];
      if (!Number.isInteger(index) || (index as number) < 0 || (index as number) >= (count ?? 0))
        fail(at, `has no motion ${index}`);
    });
  });
  checked.add(value);
  return value as unknown as SystemRecording;
}

/** One variable's samples, ready to search. */
type Track = {
  unit: string;
  times: Float64Array;
  values: Float64Array;
  /** Decimated series only: each interval's time span and its extremes. */
  bands?: { from: Float64Array; to: Float64Array; min: Float64Array; max: Float64Array };
  /** Time spans with full-rate samples, for a track with both kinds of recording. */
  exactSpans?: [number, number][];
  /** Full rate only, when there are gaps: the spans recorded; nothing is drawn between them. */
  windows?: [number, number][];
};

const tracks = new WeakMap<SystemRecording, Map<string, Track | null>>();

/** The index of the first entry of `sorted` above `value`. */
function upper(sorted: Float64Array, value: number): number {
  let low = 0;
  let high = sorted.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (sorted[mid] <= value) low = mid + 1;
    else high = mid;
  }
  return low;
}

const inWindow = (windows: [number, number][], t: number) =>
  windows.some(([a, b]) => t >= a && t <= b);

/** The last interval with a sample in any series, and the run's time at export. */
function runEnd(recording: SystemRecording): { interval: number; time: number } {
  const known = ends.get(recording);
  if (known) return known;
  const data = recording.recording;
  let interval = -1;
  for (const series of data.series) {
    const segment = series.segments[series.segments.length - 1];
    if (segment) interval = Math.max(interval, segment.start + segment.last.length - 1);
  }
  const result = { interval, time: data.end_time };
  ends.set(recording, result);
  return result;
}

const ends = new WeakMap<SystemRecording, { interval: number; time: number }>();

/**
 * A decimated series as points in time: each interval's `last` at the interval's end (the run's
 * end for the final interval), after the earliest extreme of the first interval of each segment.
 * The bands are the intervals' spans and extremes.
 */
function seriesPoints(
  recording: SystemRecording,
  series: SystemSeries,
): { times: Float64Array; values: Float64Array; bands: NonNullable<Track['bands']> } {
  const { interval: step, timestep } = recording.recording;
  const end = runEnd(recording);
  const count = series.segments.reduce((sum, segment) => sum + segment.last.length, 0);
  const times = new Float64Array(count + series.segments.length);
  const values = new Float64Array(times.length);
  const from = new Float64Array(count);
  const to = new Float64Array(count);
  const min = new Float64Array(count);
  const max = new Float64Array(count);
  let p = 0;
  let b = 0;
  const intervalEnd = (j: number) =>
    j === end.interval ? Math.min((j + 1) * step, end.time) : (j + 1) * step;
  for (const segment of series.segments) {
    const first = segment.start;
    const lowAt = first * step + segment.min_step[0] * timestep;
    const highAt = first * step + segment.max_step[0] * timestep;
    const [at, value] = lowAt <= highAt ? [lowAt, segment.min[0]] : [highAt, segment.max[0]];
    if (at < intervalEnd(first)) {
      times[p] = at;
      values[p++] = value;
    }
    for (let k = 0; k < segment.last.length; k++) {
      const j = first + k;
      times[p] = intervalEnd(j);
      values[p++] = segment.last[k];
      from[b] = j * step;
      to[b] = Math.max(from[b], intervalEnd(j));
      min[b] = segment.min[k];
      max[b++] = segment.max[k];
    }
  }
  return {
    times: times.subarray(0, p),
    values: values.subarray(0, p),
    bands: { from, to, min, max },
  };
}

function track(recording: SystemRecording, variable: string): Track | null {
  let cache = tracks.get(recording);
  if (!cache) {
    cache = new Map();
    tracks.set(recording, cache);
  }
  const known = cache.get(variable);
  if (known !== undefined) return known;
  const data = recording.recording;
  const full = data.full_rate.find((series) => series.id === variable);
  const series = data.series.find((series) => series.id === variable);
  let result: Track | null = null;
  let times: Float64Array | undefined;
  let values: Float64Array | undefined;
  let bands: Track['bands'];
  if (series) {
    const points = seriesPoints(recording, series);
    times = points.times;
    values = points.values;
    bands = points.bands;
  }
  // The native recorder includes samples within this fraction of the timestep of a window.
  // Keep the same margin as Model::snap in golf_simulation_system/src/run.rs.
  const snap = data.timestep * 1e-6;
  const windows: [number, number][] = data.full_rate_windows.map(([a, b]) => [a - snap, b + snap]);
  if (full && series && times && values) {
    // Full-rate samples inside their windows, the series' points outside them.
    const fullTimes = data.full_rate_times;
    const t = new Float64Array(times.length + fullTimes.length);
    const v = new Float64Array(t.length);
    let k = 0;
    let j = 0;
    for (let i = 0; i < times.length; i++) {
      for (; j < fullTimes.length && fullTimes[j] <= times[i]; j++) {
        if (!inWindow(windows, fullTimes[j])) continue;
        t[k] = fullTimes[j];
        v[k++] = full.values[j];
      }
      if (inWindow(windows, times[i])) continue;
      t[k] = times[i];
      v[k++] = values[i];
    }
    for (; j < fullTimes.length; j++) {
      if (!inWindow(windows, fullTimes[j])) continue;
      t[k] = fullTimes[j];
      v[k++] = full.values[j];
    }
    const exactSpans: [number, number][] = [];
    for (const [from, to] of windows) {
      let first = upper(fullTimes, from);
      if (first > 0 && fullTimes[first - 1] === from) first--;
      const last = upper(fullTimes, to) - 1;
      if (first > last) continue;
      const span = exactSpans[exactSpans.length - 1];
      if (span && fullTimes[first] <= span[1]) {
        span[1] = Math.max(span[1], fullTimes[last]);
      } else {
        exactSpans.push([fullTimes[first], fullTimes[last]]);
      }
    }
    result = {
      unit: full.unit,
      times: t.subarray(0, k),
      values: v.subarray(0, k),
      bands,
      exactSpans,
    };
  } else if (full) {
    result = { unit: full.unit, times: data.full_rate_times, values: full.values };
    if (windows.length > 1) result.windows = windows;
  } else if (series && times && values) {
    result = { unit: series.unit, times, values, bands };
  }
  if (result && !result.times.length) result = null;
  cache.set(variable, result);
  return result;
}

function interpolate(track: Track, seconds: number): number {
  const { times, values } = track;
  const after = upper(times, seconds);
  if (after === 0) return values[0];
  if (after >= times.length) return values[times.length - 1];
  const a = after - 1;
  // Between two full-rate windows nothing was recorded: hold the last value, do not draw across.
  if (track.windows && !track.windows.some(([w0, w1]) => times[a] >= w0 && times[after] <= w1))
    return values[a];
  const span = times[after] - times[a];
  if (span <= 0) return values[after];
  return values[a] + ((values[after] - values[a]) * (seconds - times[a])) / span;
}

/** The recorded variables: full-rate ones first, then the decimated series. */
export function recordedSystemVariables(recording: SystemRecording): string[] {
  const ids = recording.recording.full_rate.map((series) => series.id);
  const seen = new Set(ids);
  for (const series of recording.recording.series) if (!seen.has(series.id)) ids.push(series.id);
  return ids;
}

/**
 * The first and last recorded times, over every variable. A decimated series starts at the
 * earliest extreme of its first interval and ends at its final interval's end, or at the
 * recording's `end_time` for the run's final interval.
 */
export function systemTimeRange(recording: SystemRecording): [number, number] {
  let start = Infinity;
  let end = -Infinity;
  const times = recording.recording.full_rate_times;
  if (times.length && recording.recording.full_rate.length) {
    start = times[0];
    end = times[times.length - 1];
  }
  for (const series of recording.recording.series) {
    const points = track(recording, series.id);
    if (!points?.bands) continue;
    start = Math.min(start, points.times[0]);
    end = Math.max(end, points.times[points.times.length - 1]);
  }
  for (const event of recording.recording.events) {
    start = Math.min(start, event.time);
    end = Math.max(end, event.time);
  }
  return Number.isFinite(start) ? [start, end] : [0, 0];
}

/** A variable's unit: from its recording, else from the metadata, else ''. */
export function systemUnit(recording: SystemRecording, variable: string): string {
  return (
    track(recording, variable)?.unit ??
    recording.metadata.variables.find((v) => v.id === variable)?.unit ??
    ''
  );
}

/**
 * A variable's value at `seconds`, in its unit, interpolated linearly between the nearest
 * samples and held at the ends. Full-rate samples are used inside their windows; elsewhere each
 * interval's first and last values. `null` if the variable is not recorded.
 */
export function sampleSystem(
  recording: SystemRecording,
  variable: string,
  seconds: number,
): number | null {
  if (!Number.isFinite(seconds)) throw invalid('system.sample', 'needs finite seconds');
  const samples = track(recording, variable);
  return samples ? interpolate(samples, seconds) : null;
}

/** What a scope draws over `columns` equal spans of time: the extremes in each and its middle value. */
export type SystemTrace = {
  unit: string;
  min: Float64Array;
  max: Float64Array;
  value: Float64Array;
};

/**
 * Extremes and middle values of a variable over `columns` equal spans of `[from, to]`. A span takes
 * the samples inside it, the values at its ends and, for decimated series, the min and max of
 * each interval it overlaps outside full-rate sample spans. Spans outside the recording, or between full-rate windows of a
 * variable with no series, are NaN. `null` if not recorded.
 */
export function traceSystem(
  recording: SystemRecording,
  variable: string,
  from: number,
  to: number,
  columns: number,
): SystemTrace | null {
  const samples = track(recording, variable);
  if (!samples) return null;
  const count = Math.max(1, Math.floor(columns));
  const min = new Float64Array(count).fill(Number.NaN);
  const max = new Float64Array(count).fill(Number.NaN);
  const value = new Float64Array(count).fill(Number.NaN);
  const { times, values, bands, windows } = samples;
  const first = bands ? Math.min(times[0], bands.from[0]) : times[0];
  const last = bands
    ? Math.max(times[times.length - 1], bands.to[bands.to.length - 1])
    : times[times.length - 1];
  const width = (to - from) / count;
  for (let c = 0; c < count; c++) {
    const a = from + c * width;
    const b = a + width;
    if (b < first || a > last) continue;
    const lo0 = Math.max(a, first);
    const hi0 = Math.min(b, last);
    const after = upper(times, lo0);
    const empty = after >= times.length || times[after] > hi0;
    if (
      empty &&
      windows &&
      after > 0 &&
      after < times.length &&
      !windows.some(([w0, w1]) => times[after - 1] >= w0 && times[after] <= w1)
    )
      continue;
    let lo = Math.min(interpolate(samples, lo0), interpolate(samples, hi0));
    let hi = Math.max(interpolate(samples, lo0), interpolate(samples, hi0));
    for (let i = after; i < times.length && times[i] <= hi0; i++) {
      lo = Math.min(lo, values[i]);
      hi = Math.max(hi, values[i]);
    }
    if (bands) {
      for (let i = Math.max(0, upper(bands.to, lo0) - 1); i < bands.from.length; i++) {
        // Intervals cover [from, to); one that only touches the span stays out.
        if (bands.from[i] >= hi0 && hi0 > lo0) break;
        if (bands.to[i] <= lo0 && hi0 > lo0) continue;
        const overlapFrom = Math.max(lo0, bands.from[i]);
        const overlapTo = Math.min(hi0, bands.to[i]);
        if (samples.exactSpans?.some(([from, to]) => from <= overlapFrom && overlapTo <= to))
          continue;
        lo = Math.min(lo, bands.min[i]);
        hi = Math.max(hi, bands.max[i]);
      }
    }
    min[c] = lo;
    max[c] = hi;
    value[c] = interpolate(samples, (lo0 + hi0) / 2);
  }
  return { unit: samples.unit, min, max, value };
}

/** A rigid transform: rows of a 3×3 rotation and a translation in mm. */
type Transform = { r: number[]; t: Triple };

const IDENTITY: Transform = { r: [1, 0, 0, 0, 1, 0, 0, 0, 1], t: [0, 0, 0] };

function compose(a: Transform, b: Transform): Transform {
  const r = new Array<number>(9);
  for (let i = 0; i < 3; i++)
    for (let j = 0; j < 3; j++)
      r[i * 3 + j] =
        a.r[i * 3] * b.r[j] + a.r[i * 3 + 1] * b.r[3 + j] + a.r[i * 3 + 2] * b.r[6 + j];
  const t = [0, 1, 2].map(
    (i) => a.r[i * 3] * b.t[0] + a.r[i * 3 + 1] * b.t[1] + a.r[i * 3 + 2] * b.t[2] + a.t[i],
  ) as Triple;
  return { r, t };
}

function motionTransform(motion: SystemMotion, amount: number): Transform {
  const [x, y, z] = motion.axis;
  if (motion.kind === 'translate')
    return { r: IDENTITY.r, t: [x * amount, y * amount, z * amount] };
  const c = Math.cos(amount);
  const s = Math.sin(amount);
  const k = 1 - c;
  const r = [
    c + x * x * k,
    x * y * k - z * s,
    x * z * k + y * s,
    y * x * k + z * s,
    c + y * y * k,
    y * z * k - x * s,
    z * x * k - y * s,
    z * y * k + x * s,
    c + z * z * k,
  ];
  // p' = R (p - o) + o
  const o = motion.origin_mm ?? [0, 0, 0];
  const t = [0, 1, 2].map(
    (i) => o[i] - (r[i * 3] * o[0] + r[i * 3 + 1] * o[1] + r[i * 3 + 2] * o[2]),
  ) as Triple;
  return { r, t };
}

function quaternion(r: number[]): Quaternion {
  const [m00, m01, m02, m10, m11, m12, m20, m21, m22] = r;
  const trace = m00 + m11 + m22;
  let q: Quaternion;
  if (trace > 0) {
    const s = Math.sqrt(trace + 1) * 2;
    q = [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, s / 4];
  } else if (m00 > m11 && m00 > m22) {
    const s = Math.sqrt(1 + m00 - m11 - m22) * 2;
    q = [s / 4, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s];
  } else if (m11 > m22) {
    const s = Math.sqrt(1 + m11 - m00 - m22) * 2;
    q = [(m01 + m10) / s, s / 4, (m12 + m21) / s, (m02 - m20) / s];
  } else {
    const s = Math.sqrt(1 + m22 - m00 - m11) * 2;
    q = [(m02 + m20) / s, (m12 + m21) / s, s / 4, (m10 - m01) / s];
  }
  const length = Math.hypot(...q);
  return q.map((v) => v / length) as Quaternion;
}

/** How an exaggeration changes a motion's value before its offset and scale: `value · factor + shift`. */
export type SystemMotionScale = { factor: number; shift: number };

/** Exaggerations by body part and motion index; a motion not listed keeps its value. */
export type SystemMotionScales = ReadonlyMap<string, readonly SystemMotionScale[]>;

/**
 * The exaggeration of each motion for one factor per `views.exaggeration` entry, in order. At
 * factor k an entry maps each motion it lists from `value` to `about + (value − about) · k`. A
 * motion in several entries takes them in order: k₁ then k₂ gives factor k₁·k₂.
 */
export function systemMotionScales(
  recording: SystemRecording,
  values: readonly number[],
): Map<string, SystemMotionScale[]> {
  const scales = new Map<string, SystemMotionScale[]>();
  recording.views.exaggeration.forEach((entry, i) => {
    const k = values[i] ?? 1;
    if (!Number.isFinite(k)) throw invalid('system.exaggeration', 'needs finite factors');
    for (const [part, index] of entry.motions) {
      const body = recording.bodies.find((b) => b.part === part);
      if (!body) continue;
      const list = scales.get(part) ?? body.motions.map(() => ({ factor: 1, shift: 0 }));
      const { factor, shift } = list[index];
      // about + (v · factor + shift − about) · k
      list[index] = { factor: factor * k, shift: (shift - entry.about) * k + entry.about };
      scales.set(part, list);
    }
  });
  return scales;
}

function placements(
  recording: SystemRecording,
  seconds: number,
  scales?: SystemMotionScales,
): Map<string, Transform> {
  const placed = new Map<string, Transform>();
  const byPart = new Map(recording.bodies.map((body) => [body.part, body]));
  const place = (part: string): Transform => {
    const known = placed.get(part);
    if (known) return known;
    const body = byPart.get(part);
    if (!body) throw invalid('system', `no body for part "${part}"`);
    const exaggerations = scales?.get(part);
    let local = IDENTITY;
    body.motions.forEach((motion, i) => {
      const value = sampleSystem(recording, motion.variable, seconds) ?? motion.offset;
      const e = exaggerations?.[i];
      const shown = e ? value * e.factor + e.shift : value;
      const amount = (shown - motion.offset) * motion.scale;
      local = compose(motionTransform(motion, amount), local);
    });
    const world = body.parent === null ? local : compose(place(body.parent), local);
    placed.set(part, world);
    return world;
  };
  for (const body of recording.bodies) place(body.part);
  return placed;
}

/**
 * Each body's placement at `seconds`. A body's motions apply in order, each in the parent's
 * frame, after the parent's own placement: `world = parent · Mₙ ··· M₁`. Each motion moves by
 * `(value − offset) · scale` mm or rad. With `scales`, the value is first exaggerated to
 * `value · factor + shift` (see `systemMotionScales`).
 */
export function sampleSystemBodies(
  recording: SystemRecording,
  seconds: number,
  scales?: SystemMotionScales,
): Map<string, SystemPose> {
  const poses = new Map<string, SystemPose>();
  for (const [part, transform] of placements(recording, seconds, scales))
    poses.set(part, { position_mm: transform.t, rotation_xyzw: quaternion(transform.r) });
  return poses;
}

/** A point trace sampled over the recording: `points` holds x, y, z in mm for each time. */
export type SystemTracePath = { times: Float64Array; points: Float64Array };

export type SystemTracePathOptions = {
  scales?: SystemMotionScales;
  /** The most samples; 5000 by default. The step is at least one recording interval. */
  maxPoints?: number;
};

/**
 * Where a point fixed in a part (`point_mm`, in the part's own coordinates) is over the
 * recording, in world mm, at equal steps of at least one recording interval. A part without a
 * body does not move.
 */
export function systemTracePath(
  recording: SystemRecording,
  trace: SystemTraceView,
  options: SystemTracePathOptions = {},
): SystemTracePath {
  const [start, end] = systemTimeRange(recording);
  const maxPoints = Math.max(2, Math.floor(options.maxPoints ?? 5000));
  const step = Math.max(recording.recording.interval, (end - start) / (maxPoints - 1));
  const count = end > start ? Math.min(maxPoints, Math.ceil((end - start) / step) + 1) : 1;
  const times = new Float64Array(count);
  const points = new Float64Array(3 * count);
  const moves = recording.bodies.some((b) => b.part === trace.part);
  const [px, py, pz] = trace.point_mm;
  for (let i = 0; i < count; i++) {
    const t = i === count - 1 ? end : start + i * step;
    times[i] = t;
    const m = moves ? placements(recording, t, options.scales).get(trace.part) : IDENTITY;
    const { r, t: d } = m ?? IDENTITY;
    points[3 * i] = r[0] * px + r[1] * py + r[2] * pz + d[0];
    points[3 * i + 1] = r[3] * px + r[4] * py + r[5] * pz + d[1];
    points[3 * i + 2] = r[6] * px + r[7] * py + r[8] * pz + d[2];
  }
  return { times, points };
}

/** The trace up to `seconds` as overlay shapes: a line ending at the point's place, and a dot. */
export function systemTraceShapes(
  path: SystemTracePath,
  seconds: number,
  style: ShapeStyle = { color: SYSTEM_TRACE_COLOURS.light, width: 2, depth: 'front' },
): Shape[] {
  const { times, points } = path;
  if (!times.length) return [];
  const at = (i: number): Point3 => [points[3 * i], points[3 * i + 1], points[3 * i + 2]];
  const after = upper(times, seconds);
  const line: Point3[] = [];
  for (let i = 0; i < after; i++) line.push(at(i));
  let current: Point3;
  if (after === 0) current = at(0);
  else if (after >= times.length) current = at(times.length - 1);
  else {
    const a = after - 1;
    const f = (seconds - times[a]) / (times[after] - times[a] || 1);
    const p = at(a);
    const q = at(after);
    current = [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f, p[2] + (q[2] - p[2]) * f];
    line.push(current);
  }
  const shapes: Shape[] = [];
  if (line.length > 1) shapes.push({ type: 'line', points: line, style });
  shapes.push({ type: 'point', position: current, diameter: 7, style });
  return shapes;
}

export type SystemPlaybackOptions = {
  /** Draws `views.traces` in this viewer, as an overlay. */
  viewer?: Viewer;
  /** Show the traces; true by default (needs `viewer`). */
  traces?: boolean;
  /**
   * Trace colour: any CSS colour, `light-dark(a, b)` and `var(--x)` included, resolved on the
   * page for the viewer's theme. By default an orange for the viewer's light or dark theme.
   */
  traceColour?: string;
  /** The parts whose models `dispose()` removes; by default none, as the caller owns them. */
  owned?: Iterable<string>;
};

/**
 * A CSS colour as `rgb()` for a colour scheme, computed on a hidden element in the page; `null`
 * without a page, or when the browser gives something other than `rgb()`.
 */
function pageColour(css: string, scheme: 'light' | 'dark'): string | null {
  if (typeof document === 'undefined' || !document.body || typeof getComputedStyle !== 'function')
    return null;
  const probe = document.createElement('span');
  probe.style.cssText = `position:absolute;visibility:hidden;color-scheme:${scheme}`;
  probe.style.color = css;
  if (!probe.style.color) return null;
  document.body.append(probe);
  const colour = getComputedStyle(probe).color;
  probe.remove();
  return /^rgba?\(/.test(colour) ? colour : null;
}

/** An exaggeration entry and the factor the playback applies now. */
export type SystemExaggerationState = SystemExaggeration & { value: number };

/**
 * Plays a system recording: moves the parts that have bodies, draws the point traces, and tells
 * listeners the time.
 */
export class SystemPlayback extends PlaybackClock {
  /** The validated recording the playback samples. Treat it as read-only. */
  readonly recording: SystemRecording;
  readonly models: ReadonlyMap<string, Model>;
  private readonly viewer: Viewer | undefined;
  private readonly owned: Set<string>;
  private readonly overlay: string;
  private readonly traceColour: string | undefined;
  private traceStyle: { theme: 'light' | 'dark'; style: ShapeStyle } | null = null;
  private showTraces: boolean;
  private factors: number[];
  private scales: Map<string, SystemMotionScale[]>;
  private paths: SystemTracePath[] | null;

  constructor(
    recording: SystemRecordingInput,
    models: ReadonlyMap<string, Model>,
    options: SystemPlaybackOptions = {},
  ) {
    const copy = isChecked(recording) ? recording : readSystemRecording(recording);
    super('system', 0, copy.recording.end_time);
    this.recording = copy;
    this.models = new Map(models);
    if (copy.bodies.some((body) => !models.has(body.part)))
      throw invalid('system', 'missing a model for a part with a body');
    this.viewer = options.viewer;
    this.owned = new Set(options.owned ?? []);
    this.overlay = `system-traces-${Math.random().toString(36).slice(2)}`;
    this.traceColour = options.traceColour;
    this.showTraces = options.traces ?? true;
    this.factors = copy.views.exaggeration.map(() => 1);
    this.scales = new Map();
    this.paths = null;
    this.seek(this.startTime);
  }

  /** A variable's value at the current time, or `null` if it is not recorded. */
  value(variable: string): number | null {
    return sampleSystem(this.recording, variable, this.currentTime);
  }

  /** The placement of every part with a body, at the current time, with the exaggeration. */
  get poses(): Map<string, SystemPose> {
    return sampleSystemBodies(this.recording, this.currentTime, this.scales);
  }

  /** The recording's exaggeration entries with the factor each applies now (1 at first). */
  get exaggeration(): SystemExaggerationState[] {
    return this.recording.views.exaggeration.map((entry, i) => ({
      ...entry,
      value: this.factors[i],
    }));
  }

  /** Scales the motions of an exaggeration entry (by index or label) by `factor` about its `about` value. */
  setExaggeration(entry: number | string, factor: number): void {
    const index =
      typeof entry === 'number'
        ? entry
        : this.recording.views.exaggeration.findIndex((e) => e.label === entry);
    if (index < 0 || index >= this.factors.length)
      throw invalid('system.exaggeration', `no exaggeration entry ${entry}`);
    if (!Number.isFinite(factor) || factor < 0)
      throw invalid('system.exaggeration', 'factor must be zero or more');
    this.factors[index] = factor;
    this.scales = systemMotionScales(this.recording, this.factors);
    this.paths = null;
    this.seek(this.currentTime);
  }

  /** Whether the point traces are drawn. */
  get traces(): boolean {
    return this.showTraces;
  }
  set traces(show: boolean) {
    this.showTraces = show;
    if (!this.isDisposed) this.seek(this.currentTime);
  }

  /** The point traces over the whole recording, with the current exaggeration. */
  tracePaths(): SystemTracePath[] {
    this.paths ??= this.recording.views.traces.map((trace) =>
      systemTracePath(this.recording, trace, { scales: this.scales }),
    );
    return this.paths;
  }

  protected apply(seconds: number): number {
    if (!Number.isFinite(seconds)) throw invalid('system.seek', 'needs finite seconds');
    const time = Math.max(this.startTime, Math.min(this.endTime, seconds));
    for (const [part, pose] of sampleSystemBodies(this.recording, time, this.scales)) {
      this.models.get(part)?.style({
        position: pose.position_mm,
        rotation: rotationDegrees(pose.rotation_xyzw),
        duration: 0,
      });
    }
    if (this.viewer && this.recording.views.traces.length) {
      // The colour follows the viewer's theme; it is resolved again when that changes.
      const theme = this.viewer.themeName();
      if (this.traceStyle?.theme !== theme) {
        const given = this.traceColour;
        // Without a page (Node), the given text goes to the viewer as it is.
        const resolved =
          given && typeof document !== 'undefined' ? pageColour(given, theme) : given;
        const color = resolved || SYSTEM_TRACE_COLOURS[theme];
        this.traceStyle = { theme, style: { color, width: 2, depth: 'front' } };
      }
      const style = this.traceStyle.style;
      this.viewer.setOverlay(
        this.overlay,
        this.showTraces
          ? this.tracePaths().flatMap((path) => systemTraceShapes(path, time, style))
          : null,
      );
    }
    return time;
  }

  /**
   * Stops playback, removes the trace overlay and the models the playback loaded itself
   * (`loadSystemRecording`), and leaves models the caller gave it.
   */
  async dispose(): Promise<void> {
    if (!this.stop()) return;
    if (this.viewer && this.recording.views.traces.length) {
      try {
        this.viewer.setOverlay(this.overlay, null);
      } catch {
        // The viewer was disposed first; its overlays went with it.
      }
    }
    await Promise.all(
      [...this.models].filter(([part]) => this.owned.has(part)).map(([, model]) => model.remove()),
    );
  }
}

/** What `Viewer.load` takes. */
type ViewerSource = Parameters<Viewer['load']>[0];

export type SystemLoadOptions = {
  /**
   * The recording's URL, against which `transfer_url` parts are resolved. Set from the response
   * when `loadSystemRecording` fetches the recording itself; else the page's URL.
   */
  url?: string | URL;
  /**
   * What `Viewer.load` takes for a part, in place of the default: a part's `transfer` is base64
   * text of a golf transfer file, and its `transfer_url` is fetched (a transfer file, or base64
   * text of one). `url` is the part's `transfer_url` resolved against the recording's URL.
   */
  partSource?: (part: SystemPart, url: string | null) => ViewerSource | Promise<ViewerSource>;
  /**
   * Models the caller loaded and owns, by part name, used in place of loading those parts. The
   * playback moves them but never removes them.
   */
  models?: ReadonlyMap<string, Model>;
  /**
   * Models the caller owns and shares between recordings, by part name. A part found here is
   * used as it is; a part missing here is loaded once (also when several recordings load at the
   * same time), added here, and belongs to the caller as well. The playback never removes these
   * models: remove them with `model.remove()`, and clear the map, once no playback uses them.
   * Parts with the same name must have the same geometry. `models` is looked in first.
   */
  sharedModels?: Map<string, Model>;
} & Omit<SystemPlaybackOptions, 'viewer' | 'owned'>;

/** Parts being loaded into a `sharedModels` map, so that each is loaded once. */
const sharedLoads = new WeakMap<Map<string, Model>, Map<string, Promise<Model>>>();

/** Bytes that may be gzip-compressed (`.json.gz` served without `Content-Encoding`). */
async function gunzip(bytes: Uint8Array): Promise<Uint8Array> {
  if (bytes.length < 2 || bytes[0] !== 0x1f || bytes[1] !== 0x8b) return bytes;
  const stream = new Blob([bytes as BlobPart])
    .stream()
    .pipeThrough(new DecompressionStream('gzip'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/**
 * Fetches and validates a system recording: JSON, or gzipped JSON. Returns it with the URL it
 * came from, for resolving `transfer_url` parts.
 */
export async function fetchSystemRecording(
  url: string | URL,
  init?: RequestInit,
): Promise<{ recording: SystemRecording; url: string }> {
  const response = await fetch(url, init);
  if (!response.ok) throw invalid('system', `${url} answered ${response.status}`);
  const bytes = await gunzip(new Uint8Array(await response.arrayBuffer()));
  const recording = readSystemRecording(JSON.parse(new TextDecoder().decode(bytes)));
  return { recording, url: response.url || String(url) };
}

/** A fetched part file: a transfer file, base64 text of one, or another model file by name. */
async function fetchPart(url: string): Promise<ViewerSource> {
  const response = await fetch(url);
  if (!response.ok) throw invalid('system', `part ${url} answered ${response.status}`);
  const bytes = new Uint8Array(await response.arrayBuffer());
  if (isTransfer(bytes)) return bytes;
  const head = new TextDecoder().decode(bytes.subarray(0, 64)).trim();
  if (/^[A-Za-z0-9+/=\s]+$/.test(head)) {
    try {
      const decoded = transferBytes(new TextDecoder().decode(bytes).replace(/\s+/g, ''));
      if (isTransfer(decoded)) return decoded;
    } catch {
      // Not base64: let the viewer read it by its name.
    }
  }
  return url;
}

/**
 * Validates a recording (or fetches it from a URL), loads its parts and returns its playback.
 * Parts come inline (`transfer`) or from `transfer_url`, resolved against the recording's URL.
 *
 * Who owns the part models: models given in `models` or `sharedModels`, and parts loaded into
 * `sharedModels`, belong to the caller, and the playback never removes them. Without those
 * options the playback owns the models it loads and removes them when disposed. Dispose the
 * playback before the viewer.
 */
export async function loadSystemRecording(
  viewer: Viewer,
  input: unknown,
  options: SystemLoadOptions = {},
): Promise<SystemPlayback> {
  let base = options.url ? String(options.url) : undefined;
  let recording: SystemRecording;
  if (typeof input === 'string' || input instanceof URL) {
    const fetched = await fetchSystemRecording(input);
    recording = fetched.recording;
    base ??= fetched.url;
  } else recording = readSystemRecording(input);
  base ??= globalThis.location?.href;
  const given = options.models ?? new Map<string, Model>();
  const shared = options.sharedModels;
  const models = new Map<string, Model>();
  const owned: string[] = [];
  const removeOwned = () =>
    Promise.all(owned.map((part) => models.get(part)?.remove()).filter(Boolean));
  const load = async (part: SystemPart): Promise<Model> => {
    const url = part.transfer_url ? new URL(part.transfer_url, base).href : null;
    const source = options.partSource
      ? await options.partSource(part, url)
      : url
        ? await fetchPart(url)
        : transferBytes(part.transfer ?? '');
    return viewer.load(source);
  };
  const loadShared = (part: SystemPart, into: Map<string, Model>): Promise<Model> => {
    let pending = sharedLoads.get(into);
    if (!pending) {
      pending = new Map();
      sharedLoads.set(into, pending);
    }
    const known = pending.get(part.name);
    if (known) return known;
    const loading = load(part).then(
      (model) => {
        into.set(part.name, model);
        pending.delete(part.name);
        return model;
      },
      (error: unknown) => {
        pending.delete(part.name);
        throw error;
      },
    );
    pending.set(part.name, loading);
    return loading;
  };
  try {
    for (const part of recording.parts) {
      const existing = given.get(part.name) ?? shared?.get(part.name);
      if (existing) models.set(part.name, existing);
      else if (shared) models.set(part.name, await loadShared(part, shared));
      else {
        models.set(part.name, await load(part));
        owned.push(part.name);
      }
    }
    return new SystemPlayback(recording, models, { ...options, viewer, owned });
  } catch (error) {
    await removeOwned();
    throw error;
  }
}
