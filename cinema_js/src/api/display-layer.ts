// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Model, Node } from './model.ts';
import type { EdgeDisplay, InstanceStyle } from './port.ts';

/** Overrides the face fill for a view-wide wireframe without changing the saved style. */
export function edgeDisplayStyles(
  rows: InstanceStyle[],
  mode: EdgeDisplay,
  color = '#3b4550',
): InstanceStyle[] {
  if (mode !== 'wireframe') return rows;
  return rows.map((row) => ({
    ...row,
    face: { ...row.face, surface: 'wireframe' },
    edge: { ...row.edge, color },
    edges: row.edges.map((edge) => ({ ...edge, color })),
    contours: (row.wireframeContours ?? row.contours).map(({ id, style }) => ({
      id,
      style: { ...style, color },
    })),
    faces: row.faces.map(({ id, style }) => ({ id, style: { ...style, surface: 'wireframe' } })),
  }));
}

/** An appearance applied only while a named display layer is present. */
export interface DisplayStyle {
  color?: string;
  outline?: string;
  outlineDepth?: 'normal' | 'front';
  faceOpacity?: number;
  edgeOpacity?: number;
  hidden?: boolean;
  /**
   * A world placement, 16 numbers in column order, that moves the target while the layer is
   * present: each instance is drawn and picked at `transform` times its own placement. Layers
   * that move the same instance apply in the order they were first set.
   */
  transform?: readonly number[];
}

/**
 * `matrix` moved by the transforms the layers give the instance at `path`: in each layer, the row
 * at the path or its nearest ancestor applies, as for the other styles. `layers` are a model's
 * rows by path, one map for each layer in order.
 */
export function layerMatrix(
  layers: readonly ReadonlyMap<string, Readonly<DisplayStyle>>[],
  path: string,
  matrix: readonly number[],
): readonly number[] {
  let out = matrix;
  for (const layer of layers) {
    let at = path;
    for (;;) {
      const found = layer.get(at);
      if (found) {
        if (found.transform) out = multiplyMatrices(found.transform, out);
        break;
      }
      if (!at) break;
      at = at.slice(0, Math.max(0, at.lastIndexOf('/')));
    }
  }
  return out;
}

/** True for a finite rigid world placement (no scale, shear or reflection). */
export function rigidPlacement(matrix: readonly number[]): boolean {
  if (!Array.isArray(matrix) || matrix.length !== 16 || !matrix.every(Number.isFinite))
    return false;
  const tolerance = 1e-6;
  if (
    [3, 7, 11].some((i) => Math.abs(matrix[i]) > tolerance) ||
    Math.abs(matrix[15] - 1) > tolerance
  )
    return false;
  const columns = [0, 4, 8].map((start) => matrix.slice(start, start + 3));
  const dot = (a: readonly number[], b: readonly number[]) =>
    a.reduce((sum, value, i) => sum + value * b[i], 0);
  if (columns.some((column) => Math.abs(dot(column, column) - 1) > tolerance)) return false;
  if (
    Math.abs(dot(columns[0], columns[1])) > tolerance ||
    Math.abs(dot(columns[0], columns[2])) > tolerance ||
    Math.abs(dot(columns[1], columns[2])) > tolerance
  )
    return false;
  const [a, b, c] = columns;
  const determinant =
    a[0] * (b[1] * c[2] - b[2] * c[1]) -
    b[0] * (a[1] * c[2] - a[2] * c[1]) +
    c[0] * (a[1] * b[2] - a[2] * b[1]);
  return Math.abs(determinant - 1) <= tolerance;
}

/** The product `a · b` of two 4×4 matrices given as 16 numbers in column order. */
export function multiplyMatrices(a: readonly number[], b: readonly number[]): number[] {
  const out = new Array<number>(16).fill(0);
  for (let column = 0; column < 4; column++)
    for (let row = 0; row < 4; row++)
      for (let k = 0; k < 4; k++) out[column * 4 + row] += a[k * 4 + row] * b[column * 4 + k];
  return out;
}

/** A model or node and its temporary appearance. Layers do not change authored styles. */
export interface DisplayEntry {
  target: Model | Node;
  style: Readonly<DisplayStyle>;
}

/** The drawing layer's path-based copy; never holds a model handle. */
export interface DisplayRow {
  model: string;
  path: string;
  style: Readonly<DisplayStyle>;
}

/** Composes temporary appearance with resolved authored styles without modifying either. */
export function displayStyles(
  model: string,
  instances: InstanceStyle[],
  layers: Iterable<readonly DisplayRow[]>,
): InstanceStyle[] {
  const indexed = [...layers].map(
    (rows) =>
      new Map(rows.filter((row) => row.model === model).map((row) => [row.path, row.style])),
  );
  return instances.map((instance) => {
    let style: Readonly<DisplayStyle> | undefined;
    for (const layer of indexed) {
      let path = instance.path;
      for (;;) {
        const found = layer.get(path);
        if (found) {
          style = { ...style };
          for (const key of [
            'color',
            'outline',
            'outlineDepth',
            'faceOpacity',
            'edgeOpacity',
          ] as const)
            if (found[key] !== undefined) style = { ...style, [key]: found[key] };
          if (found.hidden === true) style = { ...style, hidden: true };
          if (found.transform) style = { ...style, transform: found.transform };
          break;
        }
        if (!path) break;
        path = path.slice(0, Math.max(0, path.lastIndexOf('/')));
      }
    }
    if (!style) return instance;
    const faceOpacity = style.faceOpacity ?? 1;
    const edgeOpacity = style.edgeOpacity ?? 1;
    const shown = !style.hidden;
    return {
      ...instance,
      matrix: style.transform
        ? [...layerMatrix(indexed, instance.path, instance.matrix)]
        : instance.matrix,
      pickable: shown && faceOpacity > 0 ? instance.pickable : false,
      render:
        style.outline === undefined || instance.selectedOutline
          ? instance.render
          : {
              ...instance.render,
              outline: style.outline,
              outlineDepth: style.outlineDepth ?? instance.render.outlineDepth,
            },
      face: {
        ...instance.face,
        color: style.color ?? instance.face.color,
        opacity: (instance.face.opacity ?? 1) * faceOpacity,
        visible: instance.face.visible && shown && faceOpacity > 0,
      },
      edge: {
        ...instance.edge,
        opacity: (instance.edge.opacity ?? 1) * edgeOpacity,
        visible: instance.edge.visible && shown && edgeOpacity > 0,
      },
      faces: instance.faces.map(({ id, style: face }) => ({
        id,
        style: {
          ...face,
          color: style.color ?? face.color,
          opacity: (face.opacity ?? 1) * faceOpacity,
          visible: face.visible && shown && faceOpacity > 0,
        },
      })),
    };
  });
}
