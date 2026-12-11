// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Drag handles for sections (Cinema's `tool.section_move`), with Three.js's TransformControls: an
// arrow along the section's normal, in the middle of what it cuts. Dragging it moves the plane; the
// viewer hears of each move through `onMove`. While the pointer is on a handle, the page's
// navigation does not get the press (render/port.ts asks `busy`).
//
// The handles are a scene of their own, drawn over the picture after it (`draw`) with no section
// planes, so the arrow is whole on both sides of its plane. They see the view through a camera of
// their own: orthographic controls move their camera behind the scene for picking. A perspective
// camera already casts its rays from the eye, so it uses the exact scene projection and pose.

import {
  Object3D,
  OrthographicCamera,
  PerspectiveCamera,
  type Plane,
  Scene,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { TransformControls } from 'three/examples/jsm/controls/TransformControls.js';
import { type TransformInput, threeControl } from './transform-input.ts';

type Handle = { index: number; proxy: Object3D; controls: TransformControls };

export class SectionHandles {
  /** The handles and what they move: drawn by `draw`, after the picture. */
  private readonly layer = new Scene();
  private readonly camera: () => OrthographicCamera | PerspectiveCamera;
  /** The handles' camera: see the comment above. */
  private eye: OrthographicCamera | PerspectiveCamera = new OrthographicCamera();
  private readonly element: HTMLElement;
  private readonly redraw: () => void;
  private handles: Handle[] = [];
  private input: TransformInput | undefined;

  setInput(input: TransformInput): void {
    this.input = input;
  }
  /** Called as a handle moves its section: the section's index and its new plane. */
  onMove: (index: number, plane: number[]) => void = () => {};

  constructor(
    camera: () => OrthographicCamera | PerspectiveCamera,
    element: HTMLElement,
    redraw: () => void,
  ) {
    this.camera = camera;
    this.element = element;
    this.redraw = redraw;
  }

  /** Makes a handle for each section index in `wanted`, removing the others. */
  set(wanted: number[], planes: () => Plane[]): void {
    for (const h of this.handles) this.remove(h);
    this.handles = wanted.map((index) => {
      const proxy = new Object3D();
      this.layer.add(proxy);
      this.sync();
      const controls = new TransformControls(this.eye, this.element);
      controls.setMode('translate');
      controls.setSpace('local');
      controls.showX = false;
      controls.showY = false;
      controls.attach(proxy);
      controls.disconnect();
      this.input?.add(
        { id: `section:${index}`, kind: 'section', index },
        threeControl(
          controls,
          proxy,
          () => this.element.getBoundingClientRect(),
          () => this.sync(),
          () => {
            const plane = planes()[index];
            if (plane)
              this.onMove(index, [
                plane.normal.x,
                plane.normal.y,
                plane.normal.z,
                plane.normal.dot(proxy.position),
              ]);
          },
        ),
      );
      controls.addEventListener('change', () => this.redraw());
      controls.addEventListener('objectChange', () => {
        const normal = planes()[index].normal;
        this.onMove(index, [normal.x, normal.y, normal.z, normal.dot(proxy.position)]);
      });
      this.layer.add(controls.getHelper());
      return { index, proxy, controls };
    });
  }

  /** Puts each handle in the middle of what its section cuts, along its normal (local z). */
  place(index: number, centre: Vector3, plane: Plane): void {
    const h = this.handles.find((x) => x.index === index);
    if (!h || h.controls.dragging) return;
    h.proxy.position.copy(centre);
    h.proxy.quaternion.setFromUnitVectors(new Vector3(0, 0, 1), plane.normal);
    h.proxy.updateMatrixWorld();
  }

  clearHover(): void {
    for (const h of this.handles) if (!h.controls.dragging) h.controls.axis = null;
  }

  /** Whether the pointer is on a handle, or a handle is being dragged. */
  busy(): boolean {
    return this.handles.some((h) => h.controls.dragging || h.controls.axis !== null);
  }

  /** Draws the handles over what `renderer` drew last, with no section planes. */
  draw(renderer: WebGLRenderer): void {
    if (this.handles.length === 0) return;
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

  /**
   * Makes the handles' camera the viewer's view, moved back behind everything: at each draw, and
   * when the view or the canvas changes, so a press before the next draw finds the arrow.
   */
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
    for (const h of this.handles) h.controls.camera = eye;
  }

  /** Shows or hides every handle: hidden in captures. */
  setVisible(on: boolean): void {
    for (const h of this.handles) h.controls.getHelper().visible = on;
  }

  get indices(): number[] {
    return this.handles.map((h) => h.index);
  }

  dispose(): void {
    for (const h of this.handles) this.remove(h);
    this.handles = [];
  }

  private remove(h: Handle): void {
    this.input?.remove(`section:${h.index}`);
    h.controls.detach();
    this.layer.remove(h.controls.getHelper());
    this.layer.remove(h.proxy);
    h.controls.dispose();
  }
}
