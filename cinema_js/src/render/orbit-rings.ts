// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Cinema's motion gizmo (`fog_view/src/controls.rs`): three rings about the world's X, Y and Z
// axes at the point an orbit turns about, 24 CSS pixels in radius with a 1.5 pixel stroke, drawn
// with the model while the orbit runs: solid where they are in front of it, and faint where the model
// covers them, so their place on the model shows. They grow from nothing when the orbit starts and
// shrink to nothing when it ends.

import {
  GreaterDepth,
  LessEqualDepth,
  Mesh,
  MeshBasicMaterial,
  OrthographicCamera,
  type PerspectiveCamera,
  Scene,
  TorusGeometry,
  Vector3,
  type WebGLRenderer,
} from 'three';

const RING_RADIUS_CSS = 24;
const RING_STROKE_CSS = 1.5;
/** Red, green and blue, for the X, Y and Z rings, as Cinema draws them. */
const RING_COLORS = [0xd94848, 0x398b49, 0x427bc4];
/** How much of a ring shows where the model covers it. */
const COVERED_OPACITY = 0.3;
/** How long the rings take to grow or shrink, in ms. */
const RESIZE_MS = 150;

export class OrbitRings {
  private readonly scene = new Scene();
  private readonly geometry: TorusGeometry;
  private readonly materials: MeshBasicMaterial[];
  private point: [number, number, number] | null = null;
  /** The size the rings change from and to, as a part of their full size, and when it started. */
  private from = 0;
  private to = 0;
  private start = 0;
  private readonly redraw: () => void;

  /** `redraw` asks for another frame while the rings grow or shrink. */
  constructor(redraw: () => void) {
    this.redraw = redraw;
    const tube = RING_STROKE_CSS / RING_RADIUS_CSS / 2;
    this.geometry = new TorusGeometry(1, tube, 8, 96);
    // Each ring twice, against the model's depth: solid in front of it, faint behind it.
    this.materials = RING_COLORS.flatMap((color) => [
      new MeshBasicMaterial({ color, depthFunc: LessEqualDepth, depthWrite: false }),
      new MeshBasicMaterial({
        color,
        depthFunc: GreaterDepth,
        depthWrite: false,
        transparent: true,
        opacity: COVERED_OPACITY,
      }),
    ]);
    // A torus lies in the XY plane; turn the first two to face along X and Y.
    const turns: Array<[number, number]> = [
      [0, Math.PI / 2],
      [Math.PI / 2, 0],
      [0, 0],
    ];
    turns.forEach(([x, y], i) => {
      for (const material of this.materials.slice(i * 2, i * 2 + 2)) {
        const ring = new Mesh(this.geometry, material);
        ring.rotation.set(x, y, 0);
        this.scene.add(ring);
      }
    });
  }

  /** The point the rings are about; `null` shrinks them away about the last point. */
  set(point: [number, number, number] | null, now = performance.now()): void {
    const to = point ? 1 : 0;
    if (point) {
      this.point = point;
    }
    if (to !== this.to) {
      this.from = this.size(now);
      this.to = to;
      this.start = now;
    }
  }

  get shown(): boolean {
    return this.to === 1;
  }

  /** The rings' size at `now`, as a part of their full size: eased from `from` to `to`. */
  private size(now: number): number {
    const reduced = globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true;
    const t = reduced ? 1 : Math.min(1, Math.max(0, (now - this.start) / RESIZE_MS));
    const eased = 1 - (1 - t) ** 3;
    return this.from + (this.to - this.from) * eased;
  }

  /**
   * Draws the rings into what the renderer drew, against its depth, at a fixed size on the screen.
   * The renderer must not have cleared its depth since it drew the model.
   */
  draw(
    renderer: WebGLRenderer,
    camera: OrthographicCamera | PerspectiveCamera,
    cssHeight: number,
  ): void {
    const size = this.size(performance.now());
    if (size !== this.to) {
      this.redraw();
    }
    if (!this.point || size <= 0) {
      return;
    }
    const height = !(camera instanceof OrthographicCamera)
      ? (2 *
          Math.max(
            camera.near,
            -new Vector3(...this.point).applyMatrix4(camera.matrixWorldInverse).z,
          ) *
          Math.tan((camera.fov * Math.PI) / 360)) /
        camera.zoom
      : (camera.top - camera.bottom) / camera.zoom;
    this.scene.position.set(...this.point);
    this.scene.scale.setScalar((height / cssHeight) * RING_RADIUS_CSS * size);
    const clear = renderer.autoClear;
    renderer.autoClear = false;
    renderer.render(this.scene, camera);
    renderer.autoClear = clear;
  }

  dispose(): void {
    this.geometry.dispose();
    for (const material of this.materials) {
      material.dispose();
    }
  }
}
