// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CameraState } from './camera.ts';
import type { Point3, Shape } from './shapes.ts';

/** Places overlay text in CSS pixels over either renderer's canvas. */
export function overlayLabels(holder: HTMLElement) {
  const groups = new Map<string, HTMLElement[]>();
  const positions = new Map<HTMLElement, Point3>();
  let camera: CameraState | undefined;
  const update = () => {
    if (!camera) return;
    const { direction: d, up, target, height } = camera;
    const right: Point3 = [
      d[1] * up[2] - d[2] * up[1],
      d[2] * up[0] - d[0] * up[2],
      d[0] * up[1] - d[1] * up[0],
    ];
    const length = Math.hypot(...right) || 1;
    const dot = (a: readonly number[], b: readonly number[]) =>
      a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for (const [label, point] of positions) {
      const offset = point.map((v, i) => v - target[i]) as Point3;
      const x =
        holder.clientWidth / 2 + ((dot(offset, right) / length) * holder.clientHeight) / height;
      const y = holder.clientHeight / 2 - (dot(offset, up) * holder.clientHeight) / height;
      label.hidden = x < 0 || y < 0 || x > holder.clientWidth || y > holder.clientHeight;
      label.style.left = `${x}px`;
      label.style.top = `${y}px`;
    }
  };
  const resize = globalThis.ResizeObserver ? new ResizeObserver(update) : null;
  resize?.observe(holder);
  return {
    setCamera(state: CameraState) {
      camera = state;
      update();
    },
    set(name: string, shapes: readonly Shape[] | null) {
      for (const label of groups.get(name) ?? []) {
        positions.delete(label);
        label.remove();
      }
      const labels: HTMLElement[] = [];
      const add = (point: Point3, text: string, style: Shape['style'], className?: string) => {
        const label = document.createElement('div');
        label.className = className ?? 'overlay-label';
        label.textContent = text;
        label.style.cssText = 'position:absolute;pointer-events:none;white-space:nowrap';
        label.style.color = style.color;
        label.style.opacity = String(style.opacity ?? 1);
        holder.append(label);
        positions.set(label, point);
        labels.push(label);
      };
      for (const shape of shapes ?? []) {
        if (shape.type === 'label') add(shape.position, shape.text, shape.style, shape.className);
        if (shape.type === 'dimension' && shape.text)
          add(
            shape.a.map((v, i) => (v + shape.b[i]) / 2) as Point3,
            shape.text,
            shape.style,
            'dim',
          );
      }
      groups.set(name, labels);
      update();
    },
    update,
    dispose() {
      resize?.disconnect();
      for (const labels of groups.values()) for (const label of labels) label.remove();
      groups.clear();
      positions.clear();
    },
  };
}
