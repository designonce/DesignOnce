// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { type Camera, cameraState } from '../core/camera.ts';
import { REFERENCE_KEYS } from '../core/placement-keys.ts';
import type { Point3, Shape } from '../core/shapes.ts';
import { cross, normalize, type Vec3 } from '../core/vec3.ts';
import type { Box } from '../core/views.ts';
import { type GroupColour, groupHex } from './groups.ts';
import type { PortInput, RenderPort } from './port.ts';
import { referenceSize } from './reference-size.ts';
import type { Reference, References } from './references.ts';

/** Places reference geometry and draws the placed shapes and current preview. */
export class ReferenceTool {
  private enabled = false;
  private readonly host: {
    camera: Camera;
    port: RenderPort;
    references: References;
    group(): GroupColour;
    bounds(): Box | null;
    beforePick(): void;
    onEnabled(): void;
    onChanged(): void;
  };
  private readonly stop: () => void;
  private previous: string | null = null;
  private altHeld = false;
  private ctrlHeld = false;
  private metaHeld = false;
  private shiftHeld = false;
  private cursor: { x: number; y: number } | null = null;
  private drawingOverride: { name: string; origin: Vec3; normal: Vec3 } | null = null;

  constructor(host: ReferenceTool['host']) {
    this.host = host;
    this.stop = host.references.onChange(() => {
      const list = host.references.list();
      if (this.previous && !list.some((r) => r.kind === 'point' && r.name === this.previous))
        this.previous = null;
      this.draw();
    });
    this.draw();
  }

  get on(): boolean {
    return this.enabled;
  }
  set on(value: boolean) {
    if (this.enabled === value) return;
    if (!value) {
      this.previous = null;
      this.host.port.setOverlay('reference-preview', null);
    }
    this.enabled = value;
    this.host.onChanged();
    if (value) {
      this.host.onEnabled();
      this.preview();
    }
  }

  /** Returns true for inputs used by the tool; navigation still gets pointer moves and keys. */
  input(input: PortInput): boolean {
    if (!this.on) return false;
    if (input.type === 'blur') {
      this.altHeld = this.ctrlHeld = this.metaHeld = this.shiftHeld = false;
      this.preview();
      return true;
    }
    if (input.type === 'keydown' || input.type === 'keyup') {
      const down = input.type === 'keydown';
      if (input.key === 'Escape' && down) {
        this.previous = null;
        this.preview();
        return true;
      }
      if (input.key === REFERENCE_KEYS.datum) this.altHeld = down;
      if (input.key === REFERENCE_KEYS.chain) this.shiftHeld = down;
      if (input.key === 'Control') this.ctrlHeld = down;
      if (input.key === 'Meta') this.metaHeld = down;
      this.preview();
      return (
        input.key === 'Alt' ||
        input.key === 'Shift' ||
        input.key === 'Control' ||
        input.key === 'Meta'
      );
    }
    if (input.type === 'pointermove') {
      if (input.device === 'mouse' || input.device === 'pen') {
        const rect = this.host.port.rect();
        this.cursor = { x: rect.left + input.x, y: rect.top + input.y };
        this.altHeld = input.altKey;
        this.shiftHeld = input.shiftKey;
        this.ctrlHeld = input.ctrlKey;
        this.metaHeld = input.metaKey;
        this.preview();
      }
      return false;
    }
    if (input.type === 'pointerleave') {
      this.cursor = null;
      this.preview();
      return false;
    }
    if (input.type !== 'click') return false;
    this.cursor = { x: input.clientX, y: input.clientY };
    this.host.beforePick();
    const state = cameraState(this.host.camera);
    const snap = input.ctrlKey || input.metaKey || this.ctrlHeld || this.metaHeld;
    const chain = input.shiftKey || this.shiftHeld;
    const datum = input.altKey || this.altHeld;
    const hit = snap ? this.host.port.snapAt(state, input.clientX, input.clientY, 8) : null;
    const surface = this.host.port.pickSurface(state, input.clientX, input.clientY);
    if (datum) {
      if (surface && (!snap || hit)) {
        const at = hit?.point ?? surface.point;
        const on = {
          model: surface.model,
          path: surface.instance,
          instance: surface.instance,
          id: surface.id,
        };
        this.add(
          chain
            ? {
                kind: 'plane',
                colour: this.host.group(),
                model: surface.model,
                origin: at,
                normal: surface.normal,
                on,
              }
            : {
                kind: 'axis',
                colour: this.host.group(),
                model: surface.model,
                anchor: at,
                direction: surface.normal,
                on,
              },
        );
      }
    } else {
      if (hit || (!snap && surface)) {
        const point = hit
          ? this.add({
              kind: 'point',
              colour: this.host.group(),
              model: hit.model,
              at: hit.point,
              snap: hit.kind,
              on: { model: hit.model, path: hit.instance, instance: hit.instance, id: hit.id },
            })
          : surface
            ? this.add({
                kind: 'point',
                colour: this.host.group(),
                model: surface.model,
                at: surface.point,
                on: {
                  model: surface.model,
                  path: surface.instance,
                  instance: surface.instance,
                  id: surface.id,
                },
              })
            : null;
        if (point) {
          const previous = this.host.references
            .list()
            .find((r) => r.kind === 'point' && r.name === this.previous);
          if (previous && chain)
            this.add({
              kind: 'line',
              colour: this.host.group(),
              model: previous.model,
              from: previous.name,
              to: point.name,
            });
          this.previous = point.name;
        }
      }
    }
    this.preview();
    return true;
  }

  private add(
    r: Reference extends infer R ? (R extends Reference ? Omit<R, 'name'> : never) : never,
  ): Reference {
    return this.host.references.add(r as Omit<Reference, 'name'>);
  }

  private size(): number {
    return referenceSize(this.host.bounds());
  }

  private plane(origin: Point3, normal: Point3, colour: string): Shape[] {
    const helper: Point3 = Math.abs(normal[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0];
    const u = normalize(cross(normal, helper));
    const v = normalize(cross(normal, u));
    const half = this.size() / 2;
    const points = [
      [-1, -1],
      [1, -1],
      [1, 1],
      [-1, 1],
    ].map(([a, b]) => origin.map((x, i) => x + half * (a * u[i] + b * v[i])) as Point3);
    return [
      {
        type: 'polygon',
        points,
        style: { color: colour, opacity: 0.3, depth: 'model', lit: false },
      },
      {
        type: 'line',
        points: [...points, points[0]],
        style: { color: colour, opacity: 0.6, depth: 'model', width: 2, onTop: true },
      },
    ];
  }

  /** Changes only the drawing; the store and its subscribers stay untouched during a drag. */
  previewReference(name: string, origin: Vec3, normal: Vec3): void {
    this.drawingOverride = { name, origin, normal };
    this.draw();
  }

  clearReferencePreview(): void {
    if (!this.drawingOverride) return;
    this.drawingOverride = null;
    this.draw();
  }

  private draw(): void {
    const shapes: Shape[] = [];
    const points = new Map<string, Vec3>();
    for (const r of this.host.references.list()) if (r.kind === 'point') points.set(r.name, r.at);
    for (const r of this.host.references.list()) {
      const color = groupHex(r.colour);
      const style = { color, depth: 'model' as const };
      if (r.kind === 'point')
        shapes.push({ type: 'point', position: r.at.toArray(), diameter: 8, style });
      if (r.kind === 'line') {
        const a = points.get(r.from),
          b = points.get(r.to);
        if (a && b)
          shapes.push({
            type: 'line',
            points: [a.toArray(), b.toArray()],
            style: { ...style, width: 2 },
          });
      }
      if (r.kind === 'axis') {
        const anchor =
          this.drawingOverride?.name === r.name ? this.drawingOverride.origin : r.anchor;
        const direction =
          this.drawingOverride?.name === r.name ? this.drawingOverride.normal : r.direction;
        shapes.push({
          type: 'line',
          points: [
            anchor.toArray(),
            anchor.map((x, i) => x + direction[i] * this.size()) as Point3,
          ],
          arrows: 'end',
          style: { ...style, width: 2 },
        });
      }
      if (r.kind === 'plane') {
        const origin =
          this.drawingOverride?.name === r.name ? this.drawingOverride.origin : r.origin;
        const normal =
          this.drawingOverride?.name === r.name ? this.drawingOverride.normal : r.normal;
        shapes.push(...this.plane(origin.toArray(), normal.toArray(), color));
      }
    }
    this.host.port.setOverlay('references', shapes.length ? shapes : null);
  }

  /** Refreshes the cursor overlay when a gizmo takes or releases the pointer. */
  refreshPreview(): void {
    this.preview();
  }

  private preview(): void {
    if (!this.on || !this.cursor || this.host.port.referenceGizmoBusy?.()) {
      this.host.port.setOverlay('reference-preview', null);
      return;
    }
    const { x, y } = this.cursor;
    const state = cameraState(this.host.camera);
    const shapes: Shape[] = [];
    const snap = this.ctrlHeld || this.metaHeld;
    const edge = snap ? this.host.port.snapAt(state, x, y, 8) : null;
    const surface = this.host.port.pickSurface(state, x, y);
    if ((edge || !snap) && surface) {
      const at = edge?.point ?? surface.point;
      const color = groupHex(this.host.group());
      if (this.altHeld && this.shiftHeld)
        shapes.push(...this.plane(at.toArray(), surface.normal.toArray(), color));
      else if (this.altHeld)
        shapes.push({
          type: 'line',
          points: [at.toArray(), at.map((v, i) => v + surface.normal[i] * this.size()) as Point3],
          arrows: 'end',
          style: { color, depth: 'model', width: 2 },
        });
      else
        shapes.push({
          type: 'point',
          position: at.toArray(),
          diameter: 12,
          style: { color, depth: 'model', opacity: 0.6 },
        });
    } else if (edge && !this.altHeld)
      shapes.push({
        type: 'point',
        position: edge.point.toArray(),
        diameter: 12,
        style: { color: groupHex(this.host.group()), depth: 'model', opacity: 0.6 },
      });
    this.host.port.setOverlay('reference-preview', shapes.length ? shapes : null);
  }

  dispose(): void {
    this.stop();
    this.host.port.setOverlay('references', null);
    this.host.port.setOverlay('reference-preview', null);
  }
}
