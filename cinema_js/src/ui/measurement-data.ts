// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Point3, Shape } from '../core/shapes.ts';
import type { InspectMeasurement, InspectReport } from '../kernel/inspect.ts';

export type MeasuredEntity = { model: string; path: string; entityId?: string };
export type MeasurementDrawing = { shapes: Shape[]; label: string; anchor: Point3 };

const annotation = (color: string): Shape['style'] => ({
  color,
  width: 5,
  depth: 'front',
});
const point = (value: readonly number[]): Point3 => [value[0], value[1], value[2]];
const midpoint = (a: Point3, b: Point3): Point3 => a.map((v, i) => (v + b[i]) / 2) as Point3;

/** ΔX, ΔY and ΔZ, in the colours of the axes. */
export const AXIS_COLOURS = ['#df4949', '#40ab59', '#687bff'];

/**
 * The legs from `a` to `b` along X, then Y, then Z, each in its axis's colour with an arrowhead
 * and no label; a leg of no length is left out.
 */
function axisLegs(a: Point3, b: Point3): Shape[] {
  const legs: Shape[] = [];
  let from = a;
  for (let axis = 0; axis < 3; axis += 1) {
    const to = from.map((v, i) => (i === axis ? b[i] : v)) as Point3;
    if (Math.abs(to[axis] - from[axis]) > 1e-6)
      legs.push({
        type: 'line',
        points: [from, to],
        arrows: 'end',
        style: { ...annotation(AXIS_COLOURS[axis]), width: 4 },
      });
    from = to;
  }
  return legs;
}

/** The report's witnesses are in world millimetres; no renderer coordinates enter this data. */
export function measurementShapes(
  measurement: InspectMeasurement,
  report: InspectReport,
  color: string,
): MeasurementDrawing {
  const style = annotation(color);
  const witnesses = measurement.witnesses.map((w) => point(w.point));
  const a =
    witnesses[0] ?? (report.items[0]?.position ? point(report.items[0].position) : [0, 0, 0]);
  const b =
    witnesses[1] ?? (report.items[1]?.position ? point(report.items[1].position) : undefined);
  const shapes: Shape[] = [];
  const field = measurement.field;
  let anchor = a;
  if (['Radius', 'Diameter', 'MajorRadius', 'MinorRadius'].includes(field)) {
    const item = report.items[measurement.sources[0]];
    const centre = point(item?.position ?? a);
    const radius = (measurement.value ?? 0) / (field === 'Diameter' ? 2 : 1);
    const circle: Point3[] = Array.from({ length: 65 }, (_, i) => [
      centre[0] + Math.cos((i * Math.PI) / 32) * radius,
      centre[1] + Math.sin((i * Math.PI) / 32) * radius,
      centre[2],
    ]);
    shapes.push({ type: 'line', points: circle, style });
    shapes.push({ type: 'line', points: [centre, circle[0]], arrows: 'both', style });
    anchor = midpoint(centre, circle[0]);
  } else if (['Angle', 'IncludedAngle', 'AngularCoverage'].includes(field)) {
    const origin = a;
    const angle = measurement.value ?? 0;
    const radius = 10;
    const arc: Point3[] = Array.from({ length: 33 }, (_, i) => [
      origin[0] + radius * Math.cos((angle * i) / 32),
      origin[1] + radius * Math.sin((angle * i) / 32),
      origin[2],
    ]);
    shapes.push({ type: 'polygon', points: [origin, ...arc], style: { ...style, opacity: 0.12 } });
    shapes.push({ type: 'line', points: arc, style });
    shapes.push({ type: 'line', points: [origin, arc[0]], style: { ...style, dash: [5, 4] } });
    shapes.push({
      type: 'line',
      points: [origin, arc[arc.length - 1]],
      style: { ...style, dash: [5, 4] },
    });
    anchor = arc[16];
  } else if (b) {
    shapes.push({ type: 'line', points: [a, b], arrows: 'both', style });
    anchor = midpoint(a, b);
    if (field === 'MinimumDistance') shapes.push(...axisLegs(a, b));
  } else {
    shapes.push({ type: 'point', position: a, diameter: 5, style });
  }
  const label = `${measurementTitle(field)}: ${formatMeasurement(measurement)}`;
  shapes.push({
    type: 'label',
    position: anchor,
    text: label,
    className: 'golf-dimension-label',
    style,
  });
  return { shapes, label, anchor };
}

/** What the panel calls each field; any other is its name split into words. */
const TITLES: Record<string, string> = {
  SignedVolume: 'Signed volume contribution',
  PlaneSeparation: 'Parallel plane distance',
  AxisSeparation: 'Axis distance',
  RadiusDifference: 'Concentric radial distance',
  AxialOffset: 'Concentric axial offset',
  CentreDistance: 'Centre distance',
  MinimumDistance: 'Minimum distance',
  MaximumDistance: 'Maximum distance',
  DeltaX: 'ΔX',
  DeltaY: 'ΔY',
  DeltaZ: 'ΔZ',
};
/** A surface's fields the panel leaves out: coordinates, spans and internals the drawing shows. */
const HIDDEN = new Set([
  'CentreX',
  'CentreY',
  'CentreZ',
  'ExtentX',
  'ExtentY',
  'ExtentZ',
  'AxialSpan',
  'Inward',
  'AngularCoverage',
  'Position',
  'Direction',
  'Curvature',
  'Tolerance',
]);
/** The components of a minimum distance, shown beside it rather than as rows of their own. */
export const COMPONENT_FIELDS = ['DeltaX', 'DeltaY', 'DeltaZ'];
/** The order of the values between two surfaces, the most useful first. */
const PAIR_ORDER = [
  'PlaneSeparation',
  'RadiusDifference',
  'AxialOffset',
  'AxisSeparation',
  'CentreDistance',
  'MinimumDistance',
  'MaximumDistance',
  'Angle',
];
const ANGLES = new Set(['Angle', 'IncludedAngle', 'AngularCoverage']);
const COUNTS = new Set(['VertexCount', 'EdgeCount', 'FaceCount', 'ShellCount', 'Inward']);
const UNUSABLE = new Set(['WorkLimit', 'Incomplete', 'Unavailable', 'Unbounded']);

export type MeasurementRow = {
  id: string;
  section: string;
  title: string;
  measurement: InspectMeasurement;
  /** For a minimum distance, its ΔX, ΔY and ΔZ. */
  components: InspectMeasurement[];
};

export const measurementTitle = (field: string): string =>
  TITLES[field] ?? field.replace(/([a-z])([A-Z])/g, '$1 $2');

/**
 * A value with its unit: golf's unit where the report gives one, else by the field: degrees, a
 * count, or millimetres to the field's power.
 */
export function formatMeasurement(m: InspectMeasurement): string {
  if (m.value === undefined) return m.status === 'Unbounded' ? 'Unbounded' : 'Unavailable';
  const value = m.field === 'RadiusDifference' ? Math.abs(m.value) : m.value;
  if (m.unit === 'rad' || (!m.unit && ANGLES.has(m.field)))
    return `${((value * 180) / Math.PI).toFixed(2)}°`;
  if (m.unit === '°') return `${value.toFixed(2)}°`;
  if (m.unit === 'count' || (!m.unit && COUNTS.has(m.field))) return String(value);
  if (m.unit === 'unitless') return value.toFixed(2);
  if (m.unit) return `${value.toFixed(2)} ${m.unit}`;
  const unit =
    m.field === 'Area' ? 'mm²' : m.field === 'Volume' || m.field === 'SignedVolume' ? 'mm³' : 'mm';
  return `${value.toFixed(2)} ${unit}`;
}

/**
 * The panel's rows: the values between two surfaces, the most useful first, each minimum distance
 * with its components; one surface's own values, without coordinates and internals; and the
 * selection's totals.
 */
export function measurementRows(report: InspectReport, surfaces: number): MeasurementRow[] {
  const rows: MeasurementRow[] = [];
  const add = (values: InspectMeasurement[], section: string, prefix: string, all = values) => {
    rows.push(
      ...values.map((measurement, i) => ({
        id: `${prefix}:${i}:${measurement.field}`,
        section,
        title: measurementTitle(measurement.field),
        measurement,
        components:
          measurement.field === 'MinimumDistance'
            ? COMPONENT_FIELDS.map((f) =>
                all.find((v) => v.field === f && v.value !== undefined),
              ).filter((v): v is InspectMeasurement => v !== undefined)
            : [],
      })),
    );
  };
  const rank = (field: string) =>
    PAIR_ORDER.includes(field) ? PAIR_ORDER.indexOf(field) : PAIR_ORDER.length;
  for (const [i, pair] of (surfaces === 2 ? report.pairs : []).entries())
    add(
      pair.measurements
        .filter((m) => !COMPONENT_FIELDS.includes(m.field))
        .sort((a, b) => rank(a.field) - rank(b.field)),
      'Between surfaces',
      `pair${i}`,
      pair.measurements,
    );
  if (surfaces === 1)
    for (const item of report.items)
      add(
        item.measurements.filter((m) => !HIDDEN.has(m.field)),
        `Surface · ${item.kind}`,
        `surface${item.selection}`,
      );
  if (surfaces > 1) add(report.totals, 'Selection totals', 'total');
  return rows;
}

/** The row to draw first: the most useful usable value between the surfaces, else a diameter or area. */
export function preferredRow(rows: readonly MeasurementRow[]): MeasurementRow | undefined {
  const usable = rows.filter(
    (row) =>
      row.measurement.value !== undefined &&
      Number.isFinite(row.measurement.value) &&
      !UNUSABLE.has(row.measurement.status),
  );
  const between = usable.filter((row) => row.section === 'Between surfaces');
  for (const field of PAIR_ORDER.slice(0, 6)) {
    const found = between.find(
      (row) =>
        row.measurement.field === field &&
        (!['RadiusDifference', 'AxialOffset'].includes(field) ||
          Math.abs(row.measurement.value ?? 0) > 1e-9),
    );
    if (found) return found;
  }
  return (
    usable.find((row) => row.measurement.field === 'Diameter') ??
    usable.find((row) => row.measurement.field === 'Area') ??
    usable[0] ??
    rows.find((row) => row.measurement.value !== undefined)
  );
}
