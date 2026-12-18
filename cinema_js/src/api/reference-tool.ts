// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Point2, ReferenceModes } from '../core/actions.ts';
import { type Camera, cameraState } from '../core/camera.ts';
import { ViewerError } from '../core/errors.ts';
import type { Point3, Shape } from '../core/shapes.ts';
import { cross, normalize, type Vec3 } from '../core/vec3.ts';
import type { Box } from '../core/views.ts';
import { type GroupColour, groupHex } from './groups.ts';
import type { RenderPort } from './port.ts';
import { referenceSize } from './reference-size.ts';
import type { ReferenceStore } from './reference-store.ts';
import type { AnyReference, ReferenceOptions } from './reference-types.ts';

/** Places reference geometry and draws the placed shapes and current preview. */
export class ReferenceTool {
  private enabled = false;
  private readonly host: {
    camera: Camera;
    port: RenderPort;
    references: ReferenceStore;
    faceId?(model: string, path: string, record: string): string;
    addReference(options: ReferenceOptions): AnyReference;
    addChain(options: Extract<ReferenceOptions, { kind: 'point' }>, previous: string): AnyReference;
    group(): GroupColour;
    modes(): ReferenceModes;
    bounds(): Box | null;
    beforePick(): void;
    onEnabled(): void;
    onChanged(): void;
    visible(name: string): boolean;
  };
  private readonly stop: () => void;
  private previous: string | null = null;
  private choice: ReferenceModes['kind'] = 'point';
  get kind(): ReferenceModes['kind'] {
    return this.choice;
  }
  set kind(kind: ReferenceModes['kind']) {
    if (!['point', 'axis', 'plane'].includes(kind))
      throw new ViewerError('InvalidValue', 'referenceTool.kind: expected point, axis or plane');
    if (this.choice === kind) return;
    this.choice = kind;
    this.cancel();
    this.host.onChanged();
    this.refreshPreview();
  }
  private cursor: { x: number; y: number } | null = null;
  private drawingOverride: { name: string; origin: Vec3; normal: Vec3 } | null = null;

  constructor(host: ReferenceTool['host']) {
    this.host = host;
    const store = host.references;
    this.stop = store.onChange(() => {
      const list = store.list();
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
    if (typeof value !== 'boolean')
      throw new ViewerError('InvalidValue', 'referenceTool.on: expected boolean');
    if (this.enabled === value) return;
    if (!value) {
      this.cancel();
      this.host.port.setOverlay('reference-preview', null);
    }
    this.choice = 'point';
    this.enabled = value;
    this.host.onChanged();
    if (value) {
      this.host.onEnabled();
      this.refreshPreview();
    }
  }

  setModes(modes: ReferenceModes, _reason: 'input' | 'cancel'): void {
    this.preview(this.cursor ? [this.cursor.x, this.cursor.y] : null, modes, this.host.group());
  }

  cancel(): boolean {
    const pending = this.previous !== null;
    this.previous = null;
    return pending;
  }

  place(at: Point2, modes: ReferenceModes, group: GroupColour): void {
    if (!this.on) return;
    const [x, y] = at;
    this.cursor = { x, y };
    this.host.beforePick();
    const state = cameraState(this.host.camera);
    const { snap, chain, kind } = modes;
    const plane = kind === 'plane',
      axis = kind === 'axis';
    const surface = this.host.port.pickSurface(state, x, y);
    // A cap has no CAD face ID. Do not snap to an edge behind it.
    const hit = snap && surface?.id !== '' ? this.host.port.snapAt(state, x, y, 8) : null;
    if (plane || axis) {
      if (surface && (!snap || hit || !surface.id)) {
        const at = hit?.point ?? surface.point;
        const attachment = surface.id
          ? {
              on: {
                path: surface.instance,
                id: this.host.faceId?.(surface.model, surface.instance, surface.id) ?? surface.id,
              },
            }
          : {};
        this.add(
          plane
            ? {
                kind: 'plane',
                group,
                model: surface.model,
                origin: at,
                normal: surface.normal,
                ...attachment,
              }
            : {
                kind: 'axis',
                group,
                model: surface.model,
                anchor: at,
                direction: surface.normal,
                ...attachment,
              },
        );
      }
    } else {
      if (hit || (surface && (!snap || !surface.id))) {
        const options: Extract<ReferenceOptions, { kind: 'point' }> | null = hit
          ? {
              kind: 'point',
              group,
              model: hit.model,
              at: hit.point,
              snap: hit.kind,
              ...(surface && surface.model === hit.model && surface.instance === hit.instance
                ? {
                    on: {
                      path: surface.instance,
                      id:
                        this.host.faceId?.(surface.model, surface.instance, surface.id) ??
                        surface.id,
                    },
                  }
                : {}),
            }
          : surface && (!snap || !surface.id)
            ? {
                kind: 'point',
                group,
                model: surface.model,
                at: surface.point,
                ...(surface.id
                  ? {
                      on: {
                        path: surface.instance,
                        id:
                          this.host.faceId?.(surface.model, surface.instance, surface.id) ??
                          surface.id,
                      },
                    }
                  : {}),
              }
            : null;
        if (options) {
          const store = this.host.references;
          const previous = store.list().find((r) => r.kind === 'point' && r.name === this.previous);
          try {
            const point =
              previous &&
              chain &&
              previous.model === options.model &&
              previous.group === options.group
                ? this.host.addChain(options, previous.name)
                : this.add(options);
            this.previous = point.name;
          } catch (error) {
            if (!(error instanceof ViewerError)) throw error;
            // A rejected placement does not change the current chain.
          }
        }
      }
    }
    this.preview(at, modes, group);
  }

  private add(options: ReferenceOptions): AnyReference {
    return this.host.addReference(options);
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

  refreshDrawing(): void {
    this.draw();
  }

  private draw(): void {
    const shapes: Shape[] = [];
    const points = new Map<string, Vec3>();
    const store = this.host.references;
    for (const r of store.list())
      if (r.kind === 'point' && this.host.visible(r.name)) points.set(r.name, r.at);
    for (const r of store.list()) {
      if (!this.host.visible(r.name)) continue;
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
    this.preview(
      this.cursor ? [this.cursor.x, this.cursor.y] : null,
      this.host.modes(),
      this.host.group(),
    );
  }

  preview(at: Point2 | null, modes: ReferenceModes, group: GroupColour): void {
    this.cursor = at ? { x: at[0], y: at[1] } : null;
    if (!this.on || !this.cursor || this.host.port.referenceGizmoBusy?.()) {
      this.host.port.setOverlay('reference-preview', null);
      return;
    }
    const { x, y } = this.cursor;
    const state = cameraState(this.host.camera);
    const shapes: Shape[] = [];
    const { snap, kind } = modes;
    const plane = kind === 'plane',
      axis = kind === 'axis';
    const surface = this.host.port.pickSurface(state, x, y);
    const edge = snap && surface?.id !== '' ? this.host.port.snapAt(state, x, y, 8) : null;
    if ((edge || !snap || !surface?.id) && surface) {
      const at = edge?.point ?? surface.point;
      const color = groupHex(group);
      if (plane) shapes.push(...this.plane(at.toArray(), surface.normal.toArray(), color));
      else if (axis)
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
    } else if (edge && !plane && !axis)
      shapes.push({
        type: 'point',
        position: edge.point.toArray(),
        diameter: 12,
        style: { color: groupHex(group), depth: 'model', opacity: 0.6 },
      });
    this.host.port.setOverlay('reference-preview', shapes.length ? shapes : null);
  }

  dispose(): void {
    this.stop();
    this.host.port.setOverlay('references', null);
    this.host.port.setOverlay('reference-preview', null);
  }
}
