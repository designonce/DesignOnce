// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Model, Node } from './model.ts';
import type { InstanceStyle } from './port.ts';

/** An appearance applied only while a named display layer is present. */
export interface DisplayStyle {
  color?: string;
  outline?: string;
  faceOpacity?: number;
  edgeOpacity?: number;
  hidden?: boolean;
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
          for (const key of ['color', 'outline', 'faceOpacity', 'edgeOpacity'] as const)
            if (found[key] !== undefined) style = { ...style, [key]: found[key] };
          if (found.hidden === true) style = { ...style, hidden: true };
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
      pickable: shown && faceOpacity > 0 ? instance.pickable : false,
      render:
        style.outline === undefined || instance.selectedOutline
          ? instance.render
          : { ...instance.render, outline: style.outline },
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
