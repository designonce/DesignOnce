// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Datums as objects (Cinema's datum points, lines, arcs, planes and meshes): each is drawn as a
// named group of overlay shapes (`setOverlay`), and it can be changed with `set` or taken away
// with `remove`. Positions are model millimetres.

import { invalid } from '../core/errors.ts';
import type { Point3, Shape, ShapeStyle } from '../core/shapes.ts';

/** What every datum takes. */
type Common = {
  /** `#rrggbb` or a CSS colour the viewer knows; the look's datum blue by default. */
  color?: string;
  /** 0 to 1. */
  opacity?: number;
  /** Drawn over the model, not hidden by it. */
  front?: boolean;
  /** Text by the datum. */
  label?: string;
};

export type PointDatum = Common & { kind: 'point'; position: Point3; diameter?: number };
export type LineDatum = Common & {
  kind: 'line';
  points: Point3[];
  width?: number;
  arrows?: 'start' | 'end' | 'both';
};
export type ArcDatum = Common & {
  kind: 'arc';
  centre: Point3;
  /** The axis the arc turns about, right-handed. */
  normal: Point3;
  /** Where the arc starts: a point whose direction from the centre, in the arc's plane, it takes. */
  start: Point3;
  radius: number;
  /** Degrees, 360 for a whole circle. */
  angle?: number;
  width?: number;
};
export type PlaneDatum = Common & {
  kind: 'plane';
  origin: Point3;
  normal: Point3;
  /** The side of the square drawn, in mm. */
  size?: number;
};
export type MeshDatum = Common & {
  kind: 'mesh';
  /** x, y, z of each point. */
  positions: ArrayLike<number>;
  /** Three point indices for each triangle; every three points in order without. */
  triangles?: ArrayLike<number>;
};
export type DatumOptions = PointDatum | LineDatum | ArcDatum | PlaneDatum | MeshDatum;

/** The colour of a datum nothing coloured. */
export const DATUM_COLOR = '#2f6fdf';

/** What a datum needs of its viewer. */
export type DatumHost = {
  setOverlay(name: string, shapes: readonly Shape[] | null): unknown;
  /** Turns a colour the page gave into `#rrggbb`. */
  color(value: string, where: string): string;
};

let next = 0;

/** A datum shown in a viewer. */
export class Datum {
  private readonly host: DatumHost;
  private readonly name = `datum:${++next}`;
  private value: DatumOptions;
  private removed = false;

  constructor(host: DatumHost, options: DatumOptions) {
    this.host = host;
    // A copy: a page that changes its arrays later does not change what `options` says.
    this.value = structuredClone(options);
    this.draw();
  }

  /** The datum's options as they are now. */
  get options(): DatumOptions {
    return structuredClone(this.value);
  }

  /** Changes the options named; the others stay. The kind cannot change. */
  set(options: Partial<DatumOptions>): this {
    if (this.removed) throw invalid('datum', 'is removed');
    if (options.kind !== undefined && options.kind !== this.value.kind) {
      throw invalid('datum.kind', 'cannot change');
    }
    const before = this.value;
    this.value = { ...this.value, ...structuredClone(options) } as DatumOptions;
    try {
      this.draw();
    } catch (error) {
      this.value = before;
      throw error;
    }
    return this;
  }

  /** Takes the datum away. */
  remove(): void {
    if (this.removed) return;
    this.removed = true;
    this.host.setOverlay(this.name, null);
  }

  private draw(): void {
    this.host.setOverlay(
      this.name,
      datumShapes(this.value, (c, w) => this.host.color(c, w)),
    );
  }
}

const finite3 = (p: unknown): p is Point3 =>
  Array.isArray(p) && p.length === 3 && p.every((v) => Number.isFinite(v));

function need3(p: unknown, where: string): Point3 {
  if (!finite3(p)) throw invalid(where, 'needs three finite numbers');
  return p;
}

function positive(v: unknown, fallback: number, where: string): number {
  if (v === undefined) return fallback;
  if (typeof v !== 'number' || !(v > 0) || !Number.isFinite(v)) {
    throw invalid(where, 'needs a number above 0');
  }
  return v;
}

const sub = (a: Point3, b: Point3): Point3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: Point3, b: Point3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Point3, b: Point3): Point3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const scale = (a: Point3, t: number): Point3 => [a[0] * t, a[1] * t, a[2] * t];
const unit = (a: Point3, where: string): Point3 => {
  const length = Math.hypot(...a);
  if (!(length > 1e-12))
    throw invalid(where, 'needs a direction, not a point on the centre or zero');
  return scale(a, 1 / length);
};
const at = (c: Point3, u: Point3, v: Point3, a: number, b: number): Point3 => [
  c[0] + u[0] * a + v[0] * b,
  c[1] + u[1] * a + v[1] * b,
  c[2] + u[2] * a + v[2] * b,
];

/** The overlay shapes that draw a datum; checks its options. */
export function datumShapes(
  d: DatumOptions,
  color: (value: string, where: string) => string,
): Shape[] {
  const where = `add${d.kind[0].toUpperCase()}${d.kind.slice(1)}`;
  if (d.opacity !== undefined && !(d.opacity >= 0 && d.opacity <= 1)) {
    throw invalid(`${where}.opacity`, 'needs a number from 0 to 1');
  }
  const style: ShapeStyle = {
    color: color(d.color ?? DATUM_COLOR, `${where}.color`),
    opacity: d.opacity ?? 1,
    depth: d.front ? 'front' : 'normal',
  };
  const shapes: Shape[] = [];
  let anchor: Point3;
  switch (d.kind) {
    case 'point': {
      anchor = need3(d.position, `${where}.position`);
      shapes.push({
        type: 'point',
        position: anchor,
        diameter: positive(d.diameter, 8, `${where}.diameter`),
        style,
      });
      break;
    }
    case 'line': {
      if (!Array.isArray(d.points) || d.points.length < 2) {
        throw invalid(`${where}.points`, 'needs two or more points');
      }
      const points = d.points.map((p, i) => need3(p, `${where}.points[${i}]`));
      anchor = points[points.length - 1];
      shapes.push({
        type: 'line',
        points,
        arrows: d.arrows,
        style: { ...style, width: positive(d.width, 2, `${where}.width`) },
      });
      break;
    }
    case 'arc': {
      const centre = need3(d.centre, `${where}.centre`);
      const n = unit(need3(d.normal, `${where}.normal`), `${where}.normal`);
      const toward = need3(d.start, `${where}.start`);
      const r = positive(d.radius, 0, `${where}.radius`);
      const angle = d.angle ?? 360;
      if (!Number.isFinite(angle) || angle === 0 || Math.abs(angle) > 360) {
        throw invalid(`${where}.angle`, 'needs degrees, not 0, at most 360 either way');
      }
      // The start's direction, in the plane through the centre at right angles to the axis.
      const off = sub(toward, centre);
      const u = unit(sub(off, scale(n, dot(off, n))), `${where}.start`);
      const v = cross(n, u);
      const steps = Math.max(8, Math.ceil(Math.abs(angle) / 3));
      const points: Point3[] = [];
      for (let i = 0; i <= steps; i++) {
        const t = (((angle * i) / steps) * Math.PI) / 180;
        points.push(at(centre, u, v, r * Math.cos(t), r * Math.sin(t)));
      }
      anchor = points[Math.floor(steps / 2)];
      shapes.push({
        type: 'line',
        points,
        style: { ...style, width: positive(d.width, 2, `${where}.width`) },
      });
      break;
    }
    case 'plane': {
      const origin = need3(d.origin, `${where}.origin`);
      const n = unit(need3(d.normal, `${where}.normal`), `${where}.normal`);
      const half = positive(d.size, 50, `${where}.size`) / 2;
      // Any direction at right angles to the normal, then the one at right angles to both.
      const helper: Point3 = Math.abs(n[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0];
      const u = unit(cross(helper, n), `${where}.normal`);
      const v = cross(n, u);
      const corners = [
        at(origin, u, v, -half, -half),
        at(origin, u, v, half, -half),
        at(origin, u, v, half, half),
        at(origin, u, v, -half, half),
      ];
      anchor = corners[2];
      shapes.push({
        type: 'polygon',
        points: corners,
        style: { ...style, opacity: (d.opacity ?? 1) * 0.25 },
      });
      shapes.push({
        type: 'line',
        points: [...corners, corners[0]],
        style: { ...style, width: 1.5 },
      });
      break;
    }
    case 'mesh': {
      const p = d.positions;
      if (!p || p.length < 9 || p.length % 3 !== 0) {
        throw invalid(`${where}.positions`, 'needs x, y, z for three or more points');
      }
      const count = p.length / 3;
      const indices = d.triangles ?? Array.from({ length: count - (count % 3) }, (_, i) => i);
      if (indices.length % 3 !== 0)
        throw invalid(`${where}.triangles`, 'needs three indices a triangle');
      const point = (i: number): Point3 => {
        if (!(i >= 0 && i < count && Number.isInteger(i))) {
          throw invalid(`${where}.triangles`, `has ${i}, not a point's index`);
        }
        return need3([p[i * 3], p[i * 3 + 1], p[i * 3 + 2]], `${where}.positions`);
      };
      for (let t = 0; t < indices.length; t += 3) {
        shapes.push({
          type: 'polygon',
          points: [point(indices[t]), point(indices[t + 1]), point(indices[t + 2])],
          style: { ...style, lit: true },
        });
      }
      anchor = point(indices[0] ?? 0);
      break;
    }
    default:
      throw invalid('datum.kind', 'is not point, line, arc, plane or mesh');
  }
  if (d.label !== undefined) {
    shapes.push({ type: 'label', position: anchor, text: String(d.label), style });
  }
  return shapes;
}
