// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Measurements through golf's stateless query: of one selection, or between two
// (`inspect`, behind `viewer.inspect`, in golf's millimetres and degrees), and golf's whole report on
// selected entities (`inspectFaces`, for the measure tool, which reads angles in radians).

import { invalid, ViewerError } from '../core/errors.ts';
import type { OccurrenceRef } from '../core/occurrence.ts';
import type { GolfModule } from './golf-types.ts';
import type { KernelHost } from './host.ts';

/** Entities of one instance: its model, its path, and entity ids (none for the whole part). */
export type SelectionRef = { model: string; path: string; ids: string[] };

/** One entity of an instance, or the whole part, for `inspectFaces`. */
export type FaceRef = { model: string; path: string; entityId?: string };

/** Where golf measured a value: in the world, and in the part's own space. */
export interface InspectWitness {
  selection: number;
  point: number[];
  local: number[];
  derived: boolean;
  entity?: string;
  occurrence?: number;
  occurrenceRef?: OccurrenceRef;
  model?: string;
  path?: string;
}

/** One value golf measured, with its estimated error, the selections it is of, and its points. */
export interface InspectMeasurement {
  field: string;
  unit: string;
  value?: number;
  error?: number;
  status: string;
  sources: number[];
  witnesses: InspectWitness[];
}

/** One selection's shape and values. */
export interface InspectItem {
  selection: number;
  kind: string;
  position?: number[];
  direction?: number[];
  /** The face's own axes; golf_js gives none, and the measure tool then uses the world's. */
  basis: number[][];
  curvature?: string;
  measurements: InspectMeasurement[];
  tolerance?: number;
}

/** golf's report as plain data. */
export interface InspectReport {
  items: InspectItem[];
  pairs: { selections: number[]; measurements: InspectMeasurement[] }[];
  totals: InspectMeasurement[];
  diagnostics: { selection: number | undefined; message: string }[];
}

type RawReport = ReturnType<GolfModule['measure']>;
type RawMeasurement = ReturnType<RawReport['totals']>[number];
type MeasurementInput = import('../../golf_js/golf_js.js').MeasurementInput;
type WitnessEntity =
  | import('../../golf_js/golf_js.js').Face
  | import('../../golf_js/golf_js.js').Edge
  | import('../../golf_js/golf_js.js').Vertex;
type MeasurementSelection = ReturnType<GolfModule['MeasurementSelection']['part']>;
type MeasurementOptions = NonNullable<Parameters<GolfModule['measure']>[1]>;
type Input = MeasurementInput & { model: string; path: string };

/** Measures one selection, or the relation between two; `values` are the first of each field. */
export function inspect(
  host: KernelHost,
  a: SelectionRef,
  b?: SelectionRef,
): { values: Record<string, number>; report: InspectReport } {
  const report = measureSelections(host, a, b);
  const values: Record<string, number> = {};
  for (const entry of b ? report.pairs : report.items) {
    for (const m of entry.measurements) {
      const key = m.field.charAt(0).toLowerCase() + m.field.slice(1);
      if (m.value !== undefined && !(key in values)) {
        values[key] = m.value;
      }
    }
  }
  return { values, report };
}

/**
 * golf's whole report for selected entities, including parts: each one's shape and values,
 * pairwise values, totals, and the points each value was measured at.
 */
export function inspectFaces(
  host: KernelHost,
  faces: FaceRef[],
  options: { maximum?: boolean } = {},
): InspectReport {
  const query = new MeasurementQuery(host);
  const golf = host.golf;
  const settings = new golf.MeasurementSettings(
    5,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    options.maximum ?? false,
  );
  try {
    const groups = faces.map((face) =>
      query.select({
        model: face.model,
        path: face.path,
        ids: face.entityId === undefined ? [] : [face.entityId],
      }),
    );
    const pairs = groups.length === 2 ? orderedPairs(groups[0], groups[1]) : undefined;
    return query.run({ settings, pairs }, Math.PI / 180);
  } finally {
    settings.free();
    query.dispose();
  }
}

function measureSelections(
  host: KernelHost,
  a: SelectionRef,
  b: SelectionRef | undefined,
): InspectReport {
  const query = new MeasurementQuery(host);
  try {
    const first = query.select(a);
    if (first.length === 0) throw invalid('selection', 'is empty');
    const pairs = b ? orderedPairs(first, query.select(b)) : undefined;
    return query.run({ pairs }, 1);
  } finally {
    query.dispose();
  }
}

function orderedPairs(first: number[], second: number[]): [number, number][] {
  return first.flatMap((a) => second.map((b): [number, number] => [a, b]));
}

class MeasurementQuery {
  private readonly host: KernelHost;
  private readonly slots = new Map<string, number>();
  private readonly inputs: Input[] = [];
  private readonly selected: MeasurementSelection[] = [];

  constructor(host: KernelHost) {
    this.host = host;
  }

  select(ref: SelectionRef): number[] {
    const golf = this.host.golf;
    const model = this.host.model(ref.model);
    const instance = model?.instance(ref.path);
    if (!instance) {
      throw new ViewerError('NotFound', `model ${ref.model} has no instance ${ref.path}`);
    }
    const key = `${ref.model}\u0000${ref.path}`;
    let slot = this.slots.get(key);
    if (slot === undefined) {
      slot = this.inputs.length;
      this.slots.set(key, slot);
      this.inputs.push({
        model: ref.model,
        path: ref.path,
        part: instance.part,
        location: instance.location,
        occurrence_ref: this.host.occurrenceRef(ref.model, ref.path),
      });
    }
    const add = (selection: MeasurementSelection) => this.selected.push(selection) - 1;
    if (ref.ids.length === 0 || (ref.ids.length === 1 && ref.ids[0].startsWith('Body(')))
      return [add(golf.MeasurementSelection.part(slot))];
    const input = slot;
    const part = instance.part;
    const ids = ref.ids.flatMap((id) => this.host.kernelIds(ref.model, ref.path, id));
    return ids.map((text) => {
      const record = golf.VolatileRecordKey.parse(text);
      return freed(record, () => {
        if (text.startsWith('Face(')) {
          const face = part.debug_face_by_record_key(record);
          return freed(face, () => add(golf.MeasurementSelection.face(face, input)));
        }
        if (text.startsWith('Edge(')) {
          const edge = part.debug_edge_by_record_key(record);
          return freed(edge, () => add(golf.MeasurementSelection.edge(edge, input)));
        }
        if (text.startsWith('Vertex(')) {
          const vertex = part.debug_vertex_by_record_key(record);
          return freed(vertex, () => add(golf.MeasurementSelection.vertex(vertex, input)));
        }
        throw invalid('selection', 'needs a face, edge or vertex');
      });
    });
  }

  run(options: MeasurementOptions, angleScale: number): InspectReport {
    const golf = this.host.golf;
    return readReport(
      golf,
      golf.measure(this.selected, { ...options, inputs: this.inputs }),
      angleScale,
      this.inputs,
      this.host,
    );
  }

  dispose(): void {
    for (const selection of this.selected) selection.free();
  }
}

/**
 * golf's report as plain data, each of its objects freed once read; angles, which golf gives in
 * degrees, times `angleScale`.
 */
function readReport(
  golf: GolfModule,
  report: RawReport,
  angleScale: number,
  inputs: Input[],
  host: KernelHost,
): InspectReport {
  try {
    return {
      items: readAndFree(report.items(), (item) => {
        const kind = item.kind();
        const curvature = item.curvature();
        const position = item.position();
        const direction = item.direction();
        return {
          selection: item.selection(),
          kind: String(golf.MeasurementShapeKind[kind ?? golf.MeasurementShapeKind.Other]),
          position: position && [...position],
          direction: direction && [...direction],
          basis: [],
          tolerance: item.tolerance(),
          curvature: curvature === undefined ? undefined : String(golf.Curvature[curvature]),
          measurements: readMeasurements(golf, item.measurements(), angleScale, inputs, host),
        };
      }),
      pairs: readAndFree(report.pairs(), (pair) => ({
        selections: [...pair.selections()],
        measurements: readMeasurements(golf, pair.measurements(), angleScale, inputs, host),
      })),
      totals: readMeasurements(golf, report.totals(), angleScale, inputs, host),
      diagnostics: readAndFree(report.diagnostics(), (d) => ({
        selection: d.selection(),
        message: d.message(),
      })),
    };
  } finally {
    report.free();
  }
}

/** Measurements as plain data, angles times `angleScale`. */
function readMeasurements(
  golf: GolfModule,
  values: RawMeasurement[],
  angleScale: number,
  inputs: Input[],
  host: KernelHost,
): InspectMeasurement[] {
  return readAndFree(values, (value) => {
    const field = String(golf.MeasurementField[value.field()]);
    const unit = value.unit();
    const scale = unit === '°' ? angleScale : 1;
    const measured = value.value();
    const error = value.estimated_error();
    return {
      field,
      unit: unit === '°' && angleScale !== 1 ? 'rad' : unit,
      value: measured === undefined ? undefined : measured * scale,
      error: error === undefined ? undefined : error * scale,
      status: String(golf.MeasurementStatus[value.status()]),
      sources: [...value.sources()],
      witnesses: readAndFree(value.witnesses(), (w) => {
        const occurrence = w.occurrence();
        const input = occurrence === undefined ? undefined : inputs[occurrence];
        const handle = w.entity() as WitnessEntity | undefined;
        const entity =
          handle == null
            ? undefined
            : freed(handle, () => {
                const key = handle.debug_record_key();
                const text = freed(key, () => key.text());
                return input ? host.fileId(input.model, input.path, text) : text;
              });
        return {
          selection: w.selection(),
          point: [...w.point()],
          local: input
            ? host.definitionPoint(input.model, input.path, [...w.local()])
            : [...w.local()],
          derived: w.derived(),
          entity,
          occurrence,
          occurrenceRef: w.occurrence_ref(),
          model: input?.model,
          path: input?.path,
        };
      }),
    };
  });
}

function readAndFree<T extends { free(): void }, U>(objects: T[], read: (object: T) => U): U[] {
  try {
    return objects.map(read);
  } finally {
    for (const object of objects) object.free();
  }
}

/** `read()`'s result, with `object` freed after, as golf_js's objects must be. */
function freed<T>(object: { free(): void }, read: () => T): T {
  try {
    return read();
  } finally {
    object.free();
  }
}

/** What the viewer shows about a selection: the part's counts and volume, or an entity's values. */
export function info(host: KernelHost, ref: SelectionRef): Record<string, number | string> {
  const instance = host.model(ref.model)?.instance(ref.path);
  if (!instance) {
    throw new ViewerError('NotFound', `model ${ref.model} has no instance ${ref.path}`);
  }
  if (ref.ids.length > 0) {
    return inspect(host, ref).values;
  }
  const part = instance.part;
  return {
    name: part.name() ?? '',
    faces: part.num_faces(),
    edges: part.num_edges(),
    volume: part.volume(),
  };
}

/** Adds the `inspect`, `inspectFaces` and `info` requests to a kernel host. */
export function registerInspect(host: KernelHost): void {
  host.register('inspect', (p) => {
    const { a, b } = p as { a: SelectionRef; b?: SelectionRef };
    return inspect(host, a, b);
  });
  host.register('info', (p) => info(host, p as SelectionRef));
  host.register('inspectFaces', (p) => {
    const { faces, options } = p as { faces: FaceRef[]; options?: { maximum?: boolean } };
    return inspectFaces(host, faces, options);
  });
}
