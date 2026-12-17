// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  type OrthographicCamera,
  type PerspectiveCamera,
  type Plane,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { Vec3 } from '../core/vec3.ts';
import { ReferenceGizmos } from './reference-gizmos.ts';
import type { TransformInput } from './transform-input.ts';

type Handle = { index: number; key: object; gizmo: ReferenceGizmos };

/** Section handles use the same arrow and rotation rings as plane references. */
export class SectionHandles {
  private handles: Handle[] = [];
  private input: TransformInput | undefined;
  private visible = true;
  onMove: (index: number, plane: number[], final: boolean, pivot: number[], key: object) => void =
    () => {};
  onPress: (index: number) => void = () => {};

  private readonly camera: () => OrthographicCamera | PerspectiveCamera;
  private readonly element: HTMLElement;
  private readonly redraw: () => void;

  constructor(
    camera: () => OrthographicCamera | PerspectiveCamera,
    element: HTMLElement,
    redraw: () => void,
  ) {
    this.camera = camera;
    this.element = element;
    this.redraw = redraw;
  }

  setInput(input: TransformInput): void {
    this.input = input;
  }

  set(wanted: Array<{ index: number }>, planes: () => Plane[], keys: readonly object[]): void {
    if (
      wanted.length === this.handles.length &&
      wanted.every(
        ({ index }, i) => this.handles[i].index === index && this.handles[i].key === keys[index],
      )
    )
      return;
    this.dispose();
    this.handles = wanted.map(({ index }) => {
      const key = keys[index];
      const gizmo = new ReferenceGizmos(this.camera, this.element, this.redraw);
      let original: number[] | undefined;
      let pivot: number[] = [];
      let moved = false;
      const planeOf = (origin: Vec3, normal: Vec3) => [
        ...normal.toArray(),
        normal.toArray().reduce((sum, n, i) => sum + n * origin[i], 0),
      ];
      gizmo.onPreview = (_name, origin, normal) => {
        if (!original) return;
        const next = planeOf(origin, normal);
        if (
          next.every(
            (n, i) =>
              Math.abs(n - [...planes()[index].normal.toArray(), -planes()[index].constant][i]) <
              1e-12,
          )
        )
          return;
        moved = true;
        this.onMove(index, next, false, origin.toArray(), key);
      };
      gizmo.onMove = (_name, origin, normal) => {
        if (original) this.onMove(index, planeOf(origin, normal), true, origin.toArray(), key);
        original = undefined;
      };
      const control = gizmo.handleControl();
      this.input?.add(
        { id: `section:${index}`, kind: 'section', index },
        {
          hit: (at) => this.visible && control.hit(at),
          begin: (event) => {
            const plane = planes()[index];
            original = [...plane.normal.toArray(), -plane.constant];
            pivot = this.pivot(index) ?? plane.coplanarPoint(new Vector3()).toArray();
            moved = false;
            this.onPress(index);
            control.begin(event);
          },
          update: (event) => control.update(event),
          end: (event, cancel) => {
            control.end(event, cancel);
            if (cancel && moved && original) this.onMove(index, original, true, pivot, key);
            original = undefined;
          },
        },
      );
      return { index, key, gizmo };
    });
  }

  private readonly pivots = new Map<number, number[]>();
  private pivot(index: number): number[] | undefined {
    return this.pivots.get(index);
  }

  place(index: number, pivot: Vector3, plane: Plane): void {
    const handle = this.handles.find((h) => h.index === index);
    if (!handle) return;
    this.pivots.set(index, pivot.toArray());
    handle.gizmo.set([
      {
        name: `section:${index}`,
        kind: 'plane',
        origin: new Vec3(...pivot.toArray()),
        normal: new Vec3(...plane.normal.toArray()),
      },
    ]);
  }

  clearHover(): void {
    for (const h of this.handles) h.gizmo.clearHover();
  }
  busy(): boolean {
    return this.handles.some((h) => h.gizmo.busy());
  }
  draw(renderer: WebGLRenderer): void {
    if (this.visible) for (const h of this.handles) h.gizmo.draw(renderer);
  }
  sync(): void {
    for (const h of this.handles) h.gizmo.sync();
  }
  setVisible(on: boolean): void {
    this.visible = on;
  }
  get indices(): number[] {
    return this.handles.map((h) => h.index);
  }
  dispose(): void {
    for (const h of this.handles) {
      this.input?.remove(`section:${h.index}`);
      h.gizmo.dispose();
    }
    this.handles = [];
    this.pivots.clear();
  }
}
