// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  Mesh,
  MeshBasicMaterial,
  Object3D,
  OrthographicCamera,
  PerspectiveCamera,
  type Plane,
  Scene,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { TransformControls } from 'three/examples/jsm/controls/TransformControls.js';
import type { SurfaceGridLook } from '../core/surface-grid.ts';
import { type TransformInput, threeControl } from './transform-input.ts';

type Mode = 'translate' | 'rotate' | 'both';
type Handle = {
  index: number;
  mode: Mode;
  key: object;
  proxy: Object3D;
  controls: TransformControls[];
};

/** Independent translation and rotation controls share a section's proxy and one pointer owner. */
export class SectionHandles {
  private readonly layer = new Scene();
  private eye: OrthographicCamera | PerspectiveCamera = new OrthographicCamera();
  private handles: Handle[] = [];
  private input: TransformInput | undefined;
  onMove: (index: number, plane: number[], final: boolean, pivot: number[], key: object) => void =
    () => {};
  onPress: (index: number) => void = () => {};

  private readonly camera: () => OrthographicCamera | PerspectiveCamera;
  private readonly element: HTMLElement;
  private readonly redraw: () => void;
  private look: SurfaceGridLook | null = null;
  private hoverColor = '#ff7300';

  /** Applies the chosen arrow style to existing and future handles. */
  setLook(look: SurfaceGridLook | null): void {
    this.look = look;
    for (const h of this.handles) for (const c of h.controls) this.style(c);
    this.redraw();
  }

  /** Sets the active group's hover colour for outlined handles, including handles made later. */
  setHoverColor(color: string): void {
    this.hoverColor = color;
    for (const h of this.handles) for (const c of h.controls) this.style(c);
    this.redraw();
  }

  private style(controls: TransformControls): void {
    const outline = this.look?.handleStyle === 'outline';
    if (this.look?.handleStyle === 'outline') {
      const color = this.look.color;
      controls.setColors(color, color, color, this.hoverColor);
    } else controls.setColors(0xff0000, 0x00ff00, 0x0000ff, 0xffff00);
    controls.getHelper().traverse((part) => {
      if (part instanceof Mesh && part.material instanceof MeshBasicMaterial) {
        part.material.wireframe = outline;
      }
    });
  }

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

  set(
    wanted: Array<{ index: number; mode: Mode }>,
    planes: () => Plane[],
    keys: readonly object[],
  ): void {
    if (
      wanted.length === this.handles.length &&
      wanted.every((w, i) => {
        const h = this.handles[i];
        return h.index === w.index && h.mode === w.mode && h.key === keys[w.index];
      })
    )
      return;
    this.dispose();
    this.handles = wanted.map(({ index, mode }) => {
      const proxy = new Object3D();
      this.layer.add(proxy);
      this.sync();
      const key = keys[index];
      const controls = (mode === 'both' ? (['translate', 'rotate'] as const) : [mode]).map(
        (kind) => {
          const control = new TransformControls(this.eye, this.element);
          control.setMode(kind);
          control.setSpace('local');
          control.showX = kind === 'rotate';
          control.showY = kind === 'rotate';
          control.showZ = kind === 'translate';
          control.attach(proxy);
          control.disconnect();
          this.style(control);
          // Rotate exposes a screen-space ring and free rotation by default; only X/Y are wanted.
          const helper = control.getHelper();
          helper.traverse((object) => {
            if (object.name === 'E' || object.name === 'XYZE') {
              object.visible = false;
              object.layers.disableAll();
              object.raycast = () => {};
            }
          });
          let original: number[] | undefined;
          let moved = false;
          const planeNow = () => {
            const normal =
              kind === 'translate' && original
                ? new Vector3(...original.slice(0, 3))
                : new Vector3(0, 0, 1).applyQuaternion(proxy.quaternion).normalize();
            return [normal.x, normal.y, normal.z, normal.dot(proxy.position)];
          };
          const input = threeControl(
            control,
            proxy,
            () => this.element.getBoundingClientRect(),
            () => this.sync(),
          );
          this.input?.add(
            { id: `section:${index}:${kind}`, kind: 'section', index },
            {
              hit: (at) => input.hit(at),
              begin: (event) => {
                const plane = planes()[index];
                original = [...plane.normal.toArray(), -plane.constant];
                moved = false;
                this.onPress(index);
                input.begin(event);
              },
              update: (event) => input.update(event),
              end: (event, cancel) => {
                input.end(event, cancel);
                if (moved && original)
                  this.onMove(
                    index,
                    cancel ? original : planeNow(),
                    true,
                    proxy.position.toArray(),
                    key,
                  );
                original = undefined;
                moved = false;
                this.redraw();
              },
            },
          );
          control.addEventListener('change', () => this.redraw());
          control.addEventListener('objectChange', () => {
            if (!original) return;
            const next = planeNow();
            const current = planes()[index];
            if (
              current &&
              [...current.normal.toArray(), -current.constant].every(
                (v, i) => Math.abs(v - next[i]) < 1e-12,
              )
            )
              return;
            moved = true;
            this.onMove(index, next, false, proxy.position.toArray(), key);
          });
          this.layer.add(helper);
          return control;
        },
      );
      return { index, mode, key, proxy, controls };
    });
  }

  place(index: number, pivot: Vector3, plane: Plane): void {
    const h = this.handles.find((x) => x.index === index);
    if (!h || h.controls.some((c) => c.dragging)) return;
    h.proxy.position.copy(pivot);
    h.proxy.quaternion.setFromUnitVectors(new Vector3(0, 0, 1), plane.normal);
    h.proxy.updateMatrixWorld();
  }

  clearHover(): void {
    for (const h of this.handles) for (const c of h.controls) if (!c.dragging) c.axis = null;
  }

  busy(): boolean {
    return this.handles.some((h) => h.controls.some((c) => c.dragging || c.axis !== null));
  }

  draw(renderer: WebGLRenderer): void {
    if (!this.handles.length) return;
    this.sync();
    const planes = renderer.clippingPlanes;
    const autoClear = renderer.autoClear;
    try {
      renderer.clippingPlanes = [];
      renderer.autoClear = false;
      renderer.render(this.layer, this.eye);
    } finally {
      renderer.clippingPlanes = planes;
      renderer.autoClear = autoClear;
    }
  }

  sync(): void {
    const camera = this.camera();
    camera.updateMatrixWorld();
    if (camera instanceof PerspectiveCamera) {
      if (!(this.eye instanceof PerspectiveCamera)) this.replaceEye(new PerspectiveCamera());
      (this.eye as PerspectiveCamera).copy(camera);
    } else {
      if (!(this.eye instanceof OrthographicCamera)) this.replaceEye(new OrthographicCamera());
      (this.eye as OrthographicCamera).copy(camera);
      const back = camera.far - camera.near + 1;
      this.eye.position.addScaledVector(camera.getWorldDirection(new Vector3()), -back);
      this.eye.near = camera.near + back;
      this.eye.far = camera.far + back;
    }
    this.eye.updateProjectionMatrix();
    this.eye.updateMatrixWorld();
  }

  private replaceEye(eye: OrthographicCamera | PerspectiveCamera): void {
    this.eye = eye;
    for (const h of this.handles) for (const c of h.controls) c.camera = eye;
  }

  setVisible(on: boolean): void {
    for (const h of this.handles) for (const c of h.controls) c.getHelper().visible = on;
  }

  get indices(): number[] {
    return this.handles.map((h) => h.index);
  }

  dispose(): void {
    for (const h of this.handles) {
      for (const c of h.controls) {
        this.input?.remove(`section:${h.index}:${c.getMode()}`);
        c.detach();
        c.getHelper().removeFromParent();
        c.dispose();
      }
      h.proxy.removeFromParent();
    }
    this.handles = [];
  }
}
