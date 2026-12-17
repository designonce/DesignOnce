// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Point3, Shape } from '../core/shapes.ts';
import type { InspectItem, InspectMeasurement, InspectReport } from '../kernel/inspect.ts';

export type MeasuredEntity = { model: string; path: string; entityId?: string };
export type MeasurementDrawing = { shapes: Shape[]; label: string; anchor: Point3 };

const annotation = (color: string): Shape['style'] => ({
  color,
  width: 5,
  depth: 'front',
});
const point = (value: readonly number[]): Point3 => [value[0], value[1], value[2]];
const midpoint = (a: Point3, b: Point3): Point3 => a.map((v, i) => (v + b[i]) / 2) as Point3;
const add = (a: Point3, b: Point3): Point3 => a.map((v, i) => v + b[i]) as Point3;
const subtract = (a: Point3, b: Point3): Point3 => a.map((v, i) => v - b[i]) as Point3;
const scale = (a: Point3, s: number): Point3 => a.map((v) => v * s) as Point3;
const dot = (a: Point3, b: Point3): number => a.reduce((v, c, i) => v + c * b[i], 0);
const cross = (a: Point3, b: Point3): Point3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const length = (a: Point3): number => Math.sqrt(dot(a, a));
const unit = (a: Point3): Point3 | undefined => {
  const size = length(a);
  return size > 1e-10 && Number.isFinite(size) ? scale(a, 1 / size) : undefined;
};

/** Draw a circular measurement perpendicular to its axis, at the selected face's height. */
function radiusDrawing(
  measurement: InspectMeasurement,
  report: InspectReport,
  style: Shape['style'],
): { shapes: Shape[]; anchor: Point3 } | undefined {
  const item = report.items.find((candidate) => candidate.selection === measurement.sources[0]);
  const radius = (measurement.value ?? 0) / (measurement.field === 'Diameter' ? 2 : 1);
  if (!item?.position || !Number.isFinite(radius) || radius <= 0) return undefined;
  const origin = point(item.position);
  const direction = item.direction ?? (item.kind === 'Sphere' ? [0, 0, 1] : undefined);
  if (!direction) return undefined;
  const axis = unit(point(direction));
  if (!axis) return undefined;
  const coordinates = ['CentreX', 'CentreY', 'CentreZ'].map(
    (field) => item.measurements.find((m) => m.field === field)?.value,
  );
  const faceCentre = coordinates.every((value) => value !== undefined && Number.isFinite(value))
    ? point(coordinates as number[])
    : undefined;
  const witness = measurement.witnesses.find(
    (candidate) => candidate.selection === item.selection && candidate.point.every(Number.isFinite),
  );
  const surfacePoint = faceCentre ?? (witness ? point(witness.point) : origin);
  const onAxis =
    item.kind === 'Cylinder' || item.kind === 'Torus'
      ? add(origin, scale(axis, dot(subtract(surfacePoint, origin), axis)))
      : origin;
  const radial = (candidate: Point3): Point3 | undefined => {
    const fromAxis = subtract(candidate, onAxis);
    return unit(subtract(fromAxis, scale(axis, dot(fromAxis, axis))));
  };
  const fallback = unit(cross(axis, Math.abs(axis[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0]));
  const outward =
    (witness ? radial(point(witness.point)) : undefined) ??
    (faceCentre ? radial(faceCentre) : undefined) ??
    fallback;
  if (!outward) return undefined;
  let centre = onAxis;
  let first = outward;
  let second = cross(axis, first);
  if (measurement.field === 'MinorRadius' && item.kind === 'Torus') {
    const major = item.measurements.find((m) => m.field === 'MajorRadius')?.value;
    const tubeDirection =
      (witness ? radial(point(witness.point)) : undefined) ??
      (faceCentre ? radial(faceCentre) : undefined);
    if (major === undefined || !Number.isFinite(major) || !tubeDirection) return undefined;
    centre = add(onAxis, scale(tubeDirection, major));
    first = tubeDirection;
    second = axis;
  }
  const circle: Point3[] = Array.from({ length: 65 }, (_, i) =>
    add(
      centre,
      scale(
        add(
          scale(first, Math.cos((i * Math.PI) / 32)),
          scale(second, Math.sin((i * Math.PI) / 32)),
        ),
        radius,
      ),
    ),
  );
  return {
    shapes: [
      { type: 'line', points: circle, style },
      { type: 'line', points: [centre, circle[0]], arrows: 'both', style },
    ],
    anchor: midpoint(centre, circle[0]),
  };
}

/** Place the angle where the two planes meet, near the centres of the selected faces. */
function planeAngle(
  measurement: InspectMeasurement,
  report: InspectReport,
): { origin: Point3; axis: Point3; first: Point3; second: Point3; radius: number } | undefined {
  const [a, b] = measurement.sources.map((source) =>
    report.items.find((item) => item.selection === source),
  );
  if (
    a?.kind !== 'Plane' ||
    b?.kind !== 'Plane' ||
    !a.position ||
    !b.position ||
    !a.direction ||
    !b.direction
  )
    return undefined;
  const n1 = point(a.direction);
  const n2 = point(b.direction);
  // Golf reports the acute angle between unoriented plane normals (0–90°).
  const measuredN2 = dot(n1, n2) < 0 ? scale(n2, -1) : n2;
  const axis = cross(n1, measuredN2);
  const axisLength = length(axis);
  if (axisLength < 1e-6) return undefined;
  const line = scale(axis, 1 / axisLength);
  const centre = (item: InspectItem, position: number[]): Point3 => {
    const coordinates = ['CentreX', 'CentreY', 'CentreZ'].map(
      (field) => item.measurements.find((m) => m.field === field)?.value,
    );
    return coordinates.every((v) => v !== undefined && Number.isFinite(v))
      ? point(coordinates as number[])
      : point(position);
  };
  const ca = centre(a, a.position);
  const cb = centre(b, b.position);
  const middle = midpoint(ca, cb);
  // Move the midpoint onto both planes. The remaining displacement is along their intersection.
  const d1 = dot(subtract(point(a.position), middle), n1);
  const d2 = dot(subtract(point(b.position), middle), n2);
  const cosine = dot(n1, n2);
  const denominator = 1 - cosine * cosine;
  if (denominator < 1e-10) return undefined;
  const origin = add(
    middle,
    add(scale(n1, (d1 - cosine * d2) / denominator), scale(n2, (d2 - cosine * d1) / denominator)),
  );
  // The centre of each face chooses the side of the line occupied by that face.
  const faceRay = (c: Point3, n: Point3): Point3 => {
    const offset = subtract(c, origin);
    const inPlane = subtract(offset, scale(n, dot(offset, n)));
    return subtract(inPlane, scale(line, dot(inPlane, line)));
  };
  const u = faceRay(ca, n1);
  const v = faceRay(cb, n2);
  const lu = length(u);
  const lv = length(v);
  if (lu < 1e-6 || lv < 1e-6) return undefined;
  const areaSize = (item: InspectItem): number => {
    const area = item.measurements.find((m) => m.field === 'Area')?.value;
    return area && area > 0 ? Math.sqrt(area) : Infinity;
  };
  const radius = Math.max(0.1, Math.min(lu, lv, areaSize(a), areaSize(b)) * 0.7);
  // Rotating both normals by 90° about the intersection gives arms with the measured angle.
  // Choose the common sign that points away from the selected faces; if the faces balance,
  // keep the direction derived from the normals.
  const first = cross(line, n1);
  const second = cross(line, measuredN2);
  const faceScore = dot(first, u) + dot(second, v);
  const sign = faceScore > 1e-6 * (lu + lv) ? -1 : 1;
  return {
    origin,
    axis: line,
    first: scale(first, sign / length(first)),
    second: scale(second, sign / length(second)),
    radius,
  };
}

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
    const drawing = radiusDrawing(measurement, report, style);
    if (drawing) {
      shapes.push(...drawing.shapes);
      anchor = drawing.anchor;
    } else {
      shapes.push({ type: 'point', position: a, diameter: 5, style });
    }
  } else if (['Angle', 'IncludedAngle', 'AngularCoverage'].includes(field)) {
    const selected = measurement.sources.map((source) =>
      report.items.find((item) => item.selection === source),
    );
    const parallelPlanes =
      field === 'Angle' &&
      selected.length === 2 &&
      selected.every((item) => item?.kind === 'Plane' && item.direction) &&
      length(cross(point(selected[0]?.direction ?? []), point(selected[1]?.direction ?? []))) <
        1e-6;
    const planes =
      field === 'Angle' && !parallelPlanes ? planeAngle(measurement, report) : undefined;
    const origin = planes?.origin ?? a;
    const angle = planes
      ? Math.atan2(
          dot(planes.axis, cross(planes.first, planes.second)),
          dot(planes.first, planes.second),
        )
      : (measurement.value ?? 0);
    const radius = planes?.radius ?? 10;
    const arc: Point3[] = Array.from({ length: 33 }, (_, i) => {
      const t = (angle * i) / 32;
      return planes
        ? add(
            origin,
            scale(
              add(
                scale(planes.first, Math.cos(t)),
                scale(cross(planes.axis, planes.first), Math.sin(t)),
              ),
              radius,
            ),
          )
        : [origin[0] + radius * Math.cos(t), origin[1] + radius * Math.sin(t), origin[2]];
    });
    if (!parallelPlanes) {
      shapes.push({
        type: 'polygon',
        points: [origin, ...arc],
        style: { ...style, opacity: 0.12 },
      });
      shapes.push({ type: 'line', points: arc, style });
      shapes.push({ type: 'line', points: [origin, arc[0]], style: { ...style, dash: [5, 4] } });
      shapes.push({
        type: 'line',
        points: [origin, arc[arc.length - 1]],
        style: { ...style, dash: [5, 4] },
      });
      anchor = arc[16];
    }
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
