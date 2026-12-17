// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  BufferGeometry,
  DoubleSide,
  Float32BufferAttribute,
  GreaterDepth,
  LessEqualDepth,
  Material,
  Mesh,
  MeshBasicMaterial,
  Object3D,
  OrthographicCamera,
  PerspectiveCamera,
  Quaternion,
  Raycaster,
  Scene,
  Vector2,
  Vector3,
  type WebGLRenderer,
} from 'three';
import { TransformControls } from 'three/examples/jsm/controls/TransformControls.js';
import type { Point2 } from '../core/actions.ts';
import type { CameraState } from '../core/camera.ts';
import type { PointerInput } from '../core/input.ts';
import { COPY_KEY } from '../core/placement-keys.ts';
import { pixelRay, project } from '../core/projection.ts';
import { Vec3 } from '../core/vec3.ts';
import { depthRings } from './depth-rings.ts';
import { type HandleControl, threeControl } from './transform-input.ts';

const PARALLEL_RAY_TOLERANCE = 1e-10;
const RING_RADIUS_CSS = 60;
const RING_STROKE_CSS = 2;
const RING_PICK_CSS = (8 * RING_RADIUS_CSS) / 32;
const AXIS_COLORS = [0xff0000, 0x00ff00];
export const ROTATION_STEP = Math.PI / 12;
/** The local Z axis is the datum's own direction, so rotating around it has no effect. */
export const REFERENCE_RING_AXES = ['X', 'Y'] as const;
const HOVER_COLOR = 0xffff00;

export function referenceRingColor(axis: 'X' | 'Y', hovered: 'X' | 'Y' | undefined): number {
  return axis === hovered ? HOVER_COLOR : AXIS_COLORS[axis === 'X' ? 0 : 1];
}

/** Each pair is a radial tick in the local plane of the selected rotation axis. */
export function rotationTicks(axis: 'X' | 'Y' | 'Z', radius: number): Float32Array {
  const positions: number[] = [];
  for (let i = 0; i < 24; i++) {
    const angle = i * ROTATION_STEP;
    const length = (i % 6 === 0 ? 0.11 : i % 3 === 0 ? 0.085 : 0.055) * radius;
    const c = Math.cos(angle),
      s = Math.sin(angle);
    // Two triangles per tick, with a width comparable to the TransformControls ring.
    const width = radius * 0.012;
    const vertex = (r: number, side: number): [number, number, number] => {
      const u = r * c - side * s;
      const v = r * s + side * c;
      return axis === 'X' ? [0, u, v] : axis === 'Y' ? [u, 0, v] : [u, v, 0];
    };
    const a = vertex(radius - length, -width);
    const b = vertex(radius - length, width);
    const c1 = vertex(radius, -width);
    const d = vertex(radius, width);
    positions.push(...a, ...b, ...c1, ...b, ...d, ...c1);
  }
  return new Float32Array(positions);
}

/** World-space radius for a full ring of 60 CSS pixels at the datum's depth. */
export function referenceRingRadius(
  camera: OrthographicCamera | PerspectiveCamera,
  origin: Vector3,
  cssHeight: number,
): number {
  const height =
    camera instanceof OrthographicCamera
      ? (camera.top - camera.bottom) / camera.zoom
      : (2 *
          Math.max(camera.near, -origin.clone().applyMatrix4(camera.matrixWorldInverse).z) *
          Math.tan((camera.fov * Math.PI) / 360)) /
        camera.zoom;
  return (height / cssHeight) * RING_RADIUS_CSS;
}

/**
 * Turns `quaternion` so its local z axis is `normal`, by the smallest rotation from where it is.
 * A datum stores only a normal, so the rings' in-plane directions are the gizmo's own: keeping them
 * stops the other ring from jumping when a drag ends.
 */
export function alignFrame(quaternion: Quaternion, normal: Vector3): void {
  const z = new Vector3(0, 0, 1).applyQuaternion(quaternion);
  if (z.dot(normal) < -1 + 1e-9) {
    quaternion.setFromUnitVectors(new Vector3(0, 0, 1), normal);
    return;
  }
  quaternion.premultiply(new Quaternion().setFromUnitVectors(z, normal)).normalize();
}

/** Below this |cos| between the view direction and a ring's axis, a drag measures its angle on screen. */
const EDGE_ON_COS = 0.3;

export function snapRotation(angle: number): number {
  return Math.round(angle / ROTATION_STEP) * ROTATION_STEP;
}

export type ReferenceGizmo = {
  name: string;
  kind: 'axis' | 'plane';
  origin: Vec3;
  normal: Vec3;
  size?: number;
};

/** Returns the nearest reference whose line or square contains the pointer. */
export function pickReference(
  gizmos: readonly ReferenceGizmo[],
  state: CameraState,
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
): string | null {
  const x = clientX - rect.left,
    y = clientY - rect.top;
  const size = { width: rect.width, height: rect.height };
  const hits: Array<{ name: string; depth: number }> = [];
  for (const g of gizmos) {
    const side = g.size ?? state.height / 4;
    const origin = g.origin.toArray();
    const normal = g.normal.toArray();
    if (g.kind === 'axis') {
      const a = project(state, size, origin);
      const b = project(
        state,
        size,
        origin.map((v, i) => v + normal[i] * side) as [number, number, number],
      );
      const dx = b.x - a.x,
        dy = b.y - a.y;
      const t = Math.max(
        0,
        Math.min(1, ((x - a.x) * dx + (y - a.y) * dy) / (dx * dx + dy * dy || 1)),
      );
      if (
        Math.hypot(x - a.x - t * dx, y - a.y - t * dy) <= 6 &&
        (a.depth > 0 || state.projection !== 'perspective')
      )
        hits.push({ name: g.name, depth: a.depth + t * (b.depth - a.depth) });
    } else {
      const ray = pixelRay(state, size, x, y);
      const dot = (a: readonly number[], b: readonly number[]) =>
        a.reduce((sum, v, i) => sum + v * b[i], 0);
      const along = dot(ray.direction, normal);
      if (Math.abs(along) < PARALLEL_RAY_TOLERANCE) continue;
      const t =
        dot(
          origin.map((v, i) => v - ray.origin[i]),
          normal,
        ) / along;
      if (state.projection === 'perspective' && t < 0) continue;
      const point = ray.origin.map((v, i) => v + t * ray.direction[i]) as [number, number, number];
      const at = point.map((v, i) => v - origin[i]);
      const helper = Math.abs(normal[2]) < 0.9 ? [0, 0, 1] : [0, 1, 0];
      const u = new Vector3(...normal).cross(new Vector3(...helper)).normalize();
      const v = new Vector3(...normal).cross(u).normalize();
      const offset = new Vector3(...at);
      if (Math.abs(offset.dot(u)) <= side / 2 && Math.abs(offset.dot(v)) <= side / 2)
        hits.push({ name: g.name, depth: project(state, size, point).depth });
    }
  }
  return hits.sort((a, b) => a.depth - b.depth)[0]?.name ?? null;
}

/** Transform controls drawn after the picture without section clipping. */
export class ReferenceGizmos {
  private readonly layer = new Scene();
  private eye: OrthographicCamera | PerspectiveCamera = new OrthographicCamera();
  private controls: TransformControls[] = [];
  private activeDrag: TransformControls | undefined;
  private ringDrag:
    | {
        axis: 'X' | 'Y';
        normal: Vector3;
        start: Vector3;
        quaternion: Quaternion;
        /** Measure on screen around the ring's projected centre: the ring is near edge-on. */
        screen?: { x: number; y: number; start: number; sign: number };
        /** The last angle, to unwrap atan2 past ±180°. */
        angle: number;
      }
    | undefined;
  private ringPointer: { clientX: number; clientY: number } | undefined;
  private readonly ringGroup = new Object3D();
  private readonly rings = depthRings(AXIS_COLORS, RING_STROKE_CSS / RING_RADIUS_CSS);
  private readonly picker = new Raycaster();
  private moved = false;
  private ticks: Mesh | undefined;
  private copyHeld = false;
  private proxy: Object3D | undefined;
  private current: ReferenceGizmo | undefined;
  private readonly camera: () => OrthographicCamera | PerspectiveCamera;
  private readonly element: HTMLElement;
  private readonly redraw: () => void;
  onMove: (name: string, origin: Vec3, normal: Vec3, mode: 'rotate' | 'translate') => void =
    () => {};
  onPreview: (name: string, origin: Vec3, normal: Vec3) => void = () => {};
  onClearPreview: () => void = () => {};
  onBusyChange: () => void = () => {};

  constructor(
    camera: () => OrthographicCamera | PerspectiveCamera,
    element: HTMLElement,
    redraw: () => void,
  ) {
    this.camera = camera;
    this.element = element;
    this.redraw = redraw;
    // Canvas input is routed through TransformInput; controls never listen on this element.
    this.ringGroup.add(...this.rings.rings);
    this.layer.add(this.ringGroup);
    window.addEventListener('keydown', this.onKey, true);
    window.addEventListener('keyup', this.onKey, true);
  }

  set(gizmos: readonly ReferenceGizmo[]): void {
    const next = gizmos[0];
    if (
      (this.current?.name !== next?.name || this.current?.kind !== next?.kind) &&
      (this.activeDrag || this.ringDrag || this.controls.some((control) => control.dragging))
    )
      this.cancelDrag();
    if (this.controls.some((control) => control.dragging) || this.activeDrag || this.ringDrag)
      return;
    if (!next) {
      this.remove();
      this.redraw();
      return;
    }
    if (!this.current || this.current.name !== next.name || this.current.kind !== next.kind) {
      this.remove();
      this.sync();
      const proxy = new Object3D();
      this.layer.add(proxy);
      this.proxy = proxy;
      if (next.kind === 'plane') {
        const translate = new TransformControls(this.eye, this.element);
        translate.setMode('translate');
        translate.setSpace('local');
        translate.showX = false;
        translate.showY = false;
        translate.setSize(1.5);
        translate.attach(proxy);
        translate.disconnect();
        this.listen(translate);
        this.layer.add(translate.getHelper());
        this.controls = [translate];
      }
    }
    const same = this.current?.name === next.name;
    this.current = next;
    const proxy = this.proxy;
    if (!proxy) return;
    proxy.position.set(next.origin[0], next.origin[1], next.origin[2]);
    const normal = new Vector3(...next.normal).normalize();
    // Another datum starts from the fixed frame; the same one keeps its ring directions.
    if (same) alignFrame(proxy.quaternion, normal);
    else proxy.quaternion.setFromUnitVectors(new Vector3(0, 0, 1), normal);
    proxy.updateMatrixWorld();
    this.ringGroup.position.copy(proxy.position);
    this.ringGroup.quaternion.copy(proxy.quaternion);
    this.redraw();
  }

  /** Adapter for the single routed pointer, including full rotation rings. */
  handleControl(): HandleControl {
    let arrow: HandleControl | undefined;
    let arrowProxy: Object3D | undefined;
    let ring = false;
    const eventAt = (input: PointerInput): PointerEvent =>
      ({
        clientX: this.element.getBoundingClientRect().left + input.x,
        clientY: this.element.getBoundingClientRect().top + input.y,
        button: input.button,
        ctrlKey: input.ctrlKey,
        metaKey: input.metaKey,
        stopImmediatePropagation() {},
        preventDefault() {},
      }) as PointerEvent;
    const ensureArrow = (): HandleControl | undefined => {
      const proxy = this.proxy;
      const control = this.controls[0];
      if (!proxy || !control) return undefined;
      if (arrowProxy !== proxy) {
        arrow = threeControl(
          control,
          proxy,
          () => this.element.getBoundingClientRect(),
          () => this.sync(),
          () => {
            this.moved = false;
            this.onClearPreview();
            this.redraw();
          },
        );
        arrowProxy = proxy;
      }
      return arrow;
    };
    return {
      hit: (at: Point2) => {
        if (!this.proxy) return false;
        this.sync();
        const position = { clientX: at[0], clientY: at[1] } as PointerEvent;
        this.setHoveredRing(this.pickRing(position));
        const arrowHit = ensureArrow()?.hit(at) ?? false;
        this.onBusyChange();
        return !!this.hoveredRing || arrowHit;
      },
      begin: (input) => {
        const event = eventAt(input);
        // The arrow wins where its hit area overlaps a ring.
        ring =
          !(ensureArrow()?.hit([event.clientX, event.clientY]) ?? false) && !!this.pickRing(event);
        if (ring) this.chooseControl(event);
        else {
          this.copyHeld = COPY_KEY === 'Cmd' ? input.metaKey : input.ctrlKey;
          ensureArrow()?.begin(input);
        }
        this.onBusyChange();
      },
      update: (input) => {
        if (ring) this.moveRing(eventAt(input));
        else arrow?.update(input);
      },
      end: (input, cancel) => {
        if (ring) {
          if (cancel) this.cancelDrag();
          else this.endRingDrag(eventAt(input));
        } else arrow?.end(input, cancel);
        ring = false;
        this.onBusyChange();
      },
    };
  }

  clearHover(): void {
    this.leavePointer();
  }

  busy(): boolean {
    return (
      !!this.activeDrag ||
      !!this.ringDrag ||
      !!this.hoveredRing ||
      this.controls.some((control) => control.dragging || control.axis !== null)
    );
  }

  private hoveredRing: 'X' | 'Y' | undefined;

  private setHoveredRing(axis: 'X' | 'Y' | undefined): void {
    if (this.hoveredRing === axis) return;
    this.hoveredRing = axis;
    for (const ring of this.rings.rings) {
      const material = ring.material as MeshBasicMaterial;
      material.color.setHex(referenceRingColor(ring.userData.axis, axis));
    }
    this.onBusyChange();
    this.redraw();
  }

  private readonly leavePointer = (): void => {
    if (!this.ringDrag) this.setHoveredRing(undefined);
    if (!this.activeDrag) for (const control of this.controls) control.axis = null;
    this.onBusyChange();
  };

  private readonly chooseControl = (event: PointerEvent): void => {
    if (event.button !== 0 || this.activeDrag || this.ringDrag) return;
    this.setHoveredRing(this.pickRing(event));
    if (this.hoveredRing) {
      const proxy = this.proxy;
      if (!proxy) return;
      const axis = this.hoveredRing;
      const normal = new Vector3(
        ...(axis === 'X' ? [1, 0, 0] : axis === 'Y' ? [0, 1, 0] : [0, 0, 1]),
      ).applyQuaternion(proxy.quaternion);
      const toEye = this.toEye(proxy.position);
      const facing = toEye.dot(normal);
      const start =
        Math.abs(facing) >= EDGE_ON_COS ? this.ringPoint(event, normal) : normal.clone();
      if (!start) return;
      let screen: { x: number; y: number; start: number; sign: number } | undefined;
      if (Math.abs(facing) < EDGE_ON_COS) {
        const rect = this.element.getBoundingClientRect();
        const ndc = proxy.position.clone().project(this.eye);
        const x = rect.left + ((ndc.x + 1) / 2) * rect.width;
        const y = rect.top + ((1 - ndc.y) / 2) * rect.height;
        screen = {
          x,
          y,
          start: Math.atan2(event.clientY - y, event.clientX - x),
          sign: facing >= 0 ? 1 : -1,
        };
      }
      this.ringDrag = {
        axis,
        normal,
        start,
        quaternion: proxy.quaternion.clone(),
        screen,
        angle: 0,
      };
      this.copyHeld = COPY_KEY === 'Cmd' ? event.metaKey : event.ctrlKey;
      this.moved = false;
      for (const control of this.controls) control.axis = null;
      this.updateSnap();
      event.stopImmediatePropagation();
      event.preventDefault();
      this.redraw();
      return;
    }
    // The arrow takes precedence over the rings where their hit areas intersect.
    const chosen = [...this.controls].reverse().find((control) => control.axis !== null);
    if (chosen) {
      this.copyHeld = COPY_KEY === 'Cmd' ? event.metaKey : event.ctrlKey;
      this.trackPointer(event);
      this.startDrag(chosen);
    }
  };

  private startDrag(chosen: TransformControls): void {
    if (this.activeDrag) return;
    this.activeDrag = chosen;
    this.moved = false;
    this.updateSnap();
    for (const control of this.controls) {
      if (control !== chosen) {
        control.axis = null;
      }
    }
  }

  private readonly trackPointer = (event: PointerEvent): void => {
    if (this.ringDrag) {
      this.moveRing(event);
      event.stopImmediatePropagation();
      return;
    }
    this.setHoveredRing(this.pickRing(event));
  };

  private readonly onKey = (event: KeyboardEvent): void => {
    if (event.key !== (COPY_KEY === 'Cmd' ? 'Meta' : 'Control')) return;
    const held = event.type === 'keydown';
    if (held === this.copyHeld) return;
    this.copyHeld = held;
    this.updateSnap();
    if (this.ringDrag && this.ringPointer) this.moveRing(this.ringPointer);
    this.redraw();
  };

  private updateSnap(): void {
    this.clearTicks();
    const drag = this.ringDrag;
    if (!this.copyHeld || !drag || !this.proxy) return;
    const axis = drag.axis;
    const geometry = new BufferGeometry();
    geometry.setAttribute('position', new Float32BufferAttribute(rotationTicks(axis, 1), 3));
    const colour = referenceRingColor(axis, undefined);
    const material = new MeshBasicMaterial({
      color: colour,
      side: DoubleSide,
      depthTest: false,
      depthWrite: false,
    });
    // The ring stays in the drag's initial plane, not the proxy's changing orientation.
    const ticks = new Mesh(geometry, material);
    ticks.name = 'reference-rotation-ticks';
    ticks.renderOrder = 100;
    ticks.position.copy(this.proxy.position);
    ticks.quaternion.copy(drag.quaternion);
    this.ticks = ticks;
    this.layer.add(ticks);
    this.redraw();
  }

  private clearTicks(): void {
    if (!this.ticks) return;
    this.layer.remove(this.ticks);
    this.ticks.geometry.dispose();
    (this.ticks.material as MeshBasicMaterial).dispose();
    this.ticks = undefined;
    this.redraw();
  }

  private readonly cancelDrag = (): void => {
    if (this.ringDrag) {
      const drag = this.ringDrag;
      this.ringDrag = undefined;
      this.proxy?.quaternion.copy(drag.quaternion);
      this.ringGroup.quaternion.copy(drag.quaternion);
      this.moved = false;
      this.endRing();
      this.setHoveredRing(undefined);
      return;
    }
    const control = this.activeDrag;
    if (!control) return;
    control.reset();
    this.moved = false;
    control.dragging = false;
    control.axis = null;
    this.finishDrag(control);
  };

  private listen(control: TransformControls): void {
    control.addEventListener('change', () => {
      this.onBusyChange();
      this.redraw();
    });
    control.addEventListener('objectChange', () => {
      this.moved = true;
      this.previewTransform();
    });
    // A touch press has no preceding hover. The first control to hit takes that press.
    control.addEventListener('mouseDown', () => {
      this.startDrag(control);
      this.updateSnap();
    });
    control.addEventListener('mouseUp', () => this.finishDrag(control));
  }

  private finishDrag(control: TransformControls): void {
    if (this.activeDrag !== control) return;
    this.activeDrag = undefined;
    this.clearTicks();
    const reference = this.current;
    const proxy = this.proxy;
    if (this.moved && reference && proxy) {
      const normal = new Vector3(0, 0, 1).applyQuaternion(proxy.quaternion).normalize();
      const base = new Vector3(...reference.origin);
      const distance = proxy.position.clone().sub(base).dot(normal);
      const origin = reference.kind === 'plane' ? base.addScaledVector(normal, distance) : base;
      const movedOrigin = new Vec3(origin.x, origin.y, origin.z);
      const movedNormal = new Vec3(normal.x, normal.y, normal.z);
      this.current = { ...reference, origin: movedOrigin, normal: movedNormal };
      proxy.position.copy(origin);
      this.ringGroup.position.copy(origin);
      this.onMove(reference.name, movedOrigin, movedNormal, 'translate');
    }
    this.onClearPreview();
    if (!this.moved && proxy && reference) {
      proxy.position.set(...reference.origin.toArray());
      alignFrame(proxy.quaternion, new Vector3(...reference.normal).normalize());
      this.ringGroup.position.copy(proxy.position);
      this.ringGroup.quaternion.copy(proxy.quaternion);
    }
    this.moved = false;
    for (const other of this.controls) if (other !== control) other.axis = null;
    this.onBusyChange();
    this.redraw();
  }

  private ringRadius(): number {
    return referenceRingRadius(
      this.eye,
      this.proxy?.position ?? new Vector3(),
      this.element.getBoundingClientRect().height,
    );
  }

  /** Test the projected full circle, not Three's half-circle rotation picker. */
  private pickRing(event: PointerEvent): 'X' | 'Y' | undefined {
    if (!this.proxy) return undefined;
    this.sync();
    const rect = this.element.getBoundingClientRect();
    const radius = this.ringRadius();
    const origin = this.proxy.position;
    const rotation = this.proxy.quaternion;
    let closest = RING_PICK_CSS;
    let picked: 'X' | 'Y' | undefined;
    for (const axis of REFERENCE_RING_AXES) {
      let previous: Vector2 | undefined;
      for (let i = 0; i <= 96; i++) {
        const angle = (i * 2 * Math.PI) / 96;
        const c = Math.cos(angle) * radius,
          s = Math.sin(angle) * radius;
        const point = new Vector3(
          ...(axis === 'X' ? [0, c, s] : axis === 'Y' ? [c, 0, s] : [c, s, 0]),
        )
          .applyQuaternion(rotation)
          .add(origin)
          .project(this.eye);
        const pixel = new Vector2(
          rect.left + ((point.x + 1) * rect.width) / 2,
          rect.top + ((1 - point.y) * rect.height) / 2,
        );
        if (previous) {
          const segment = pixel.clone().sub(previous);
          const offset = new Vector2(event.clientX, event.clientY).sub(previous);
          const t = Math.max(0, Math.min(1, offset.dot(segment) / (segment.lengthSq() || 1)));
          const distance = offset.sub(segment.multiplyScalar(t)).length();
          if (distance < closest) {
            closest = distance;
            picked = axis;
          }
        }
        previous = pixel;
      }
    }
    return picked;
  }

  /** The unit direction from `point` towards the eye. */
  private toEye(point: Vector3): Vector3 {
    if (this.eye instanceof PerspectiveCamera)
      return this.eye.position.clone().sub(point).normalize();
    return this.eye.getWorldDirection(new Vector3()).negate();
  }

  private ringPoint(
    event: { clientX: number; clientY: number },
    normal: Vector3,
  ): Vector3 | undefined {
    const rect = this.element.getBoundingClientRect();
    this.picker.setFromCamera(
      new Vector2(
        ((event.clientX - rect.left) / rect.width) * 2 - 1,
        1 - ((event.clientY - rect.top) / rect.height) * 2,
      ),
      this.eye,
    );
    const centre = this.proxy?.position;
    if (!centre) return undefined;
    const distance = this.picker.ray.direction.dot(normal);
    if (Math.abs(distance) < 1e-5) return undefined;
    const t = centre.clone().sub(this.picker.ray.origin).dot(normal) / distance;
    if (t < 0) return undefined;
    return this.picker.ray.at(t, new Vector3()).sub(centre).normalize();
  }

  private moveRing(event: { clientX: number; clientY: number }): void {
    const drag = this.ringDrag;
    if (!drag || !this.proxy) return;
    let raw: number;
    if (drag.screen) {
      const { x, y, start, sign } = drag.screen;
      // Screen y points down, so a turn that looks anticlockwise has a falling atan2.
      raw = -sign * (Math.atan2(event.clientY - y, event.clientX - x) - start);
    } else {
      const point = this.ringPoint(event, drag.normal);
      if (!point) return;
      raw = Math.atan2(drag.normal.dot(drag.start.clone().cross(point)), drag.start.dot(point));
    }
    raw += Math.round((drag.angle - raw) / (2 * Math.PI)) * 2 * Math.PI;
    drag.angle = raw;
    let angle = raw;
    if (this.copyHeld) angle = snapRotation(angle);
    this.ringPointer = { clientX: event.clientX, clientY: event.clientY };
    this.proxy.quaternion.copy(
      new Quaternion().setFromAxisAngle(drag.normal, angle).multiply(drag.quaternion),
    );
    this.proxy.updateMatrixWorld();
    this.ringGroup.quaternion.copy(this.proxy.quaternion);
    this.moved = true;
    this.previewTransform();
    this.redraw();
  }

  private previewTransform(): void {
    if (!this.proxy || !this.current) return;
    const normal = new Vector3(0, 0, 1).applyQuaternion(this.proxy.quaternion).normalize();
    const base = new Vector3(...this.current.origin);
    const distance = this.proxy.position.clone().sub(base).dot(normal);
    const origin = this.current.kind === 'plane' ? base.addScaledVector(normal, distance) : base;
    this.ringGroup.position.copy(this.proxy.position);
    this.onPreview(
      this.current.name,
      new Vec3(origin.x, origin.y, origin.z),
      new Vec3(normal.x, normal.y, normal.z),
    );
  }

  private readonly endRingDrag = (event: PointerEvent): void => {
    if (!this.ringDrag) return;
    this.ringDrag = undefined;
    this.endRing();
    this.setHoveredRing(this.pickRing(event));
  };

  private endRing(): void {
    this.clearTicks();
    this.ringPointer = undefined;
    if (this.moved && this.current && this.proxy) {
      const normal = new Vector3(0, 0, 1).applyQuaternion(this.proxy.quaternion).normalize();
      this.onMove(
        this.current.name,
        this.current.origin,
        new Vec3(normal.x, normal.y, normal.z),
        'rotate',
      );
    }
    this.onClearPreview();
    this.moved = false;
    this.onBusyChange();
    this.redraw();
  }

  sync(): void {
    const camera = this.camera();
    camera.updateMatrixWorld();
    if (camera instanceof PerspectiveCamera) {
      if (!(this.eye instanceof PerspectiveCamera)) this.eye = new PerspectiveCamera();
      (this.eye as PerspectiveCamera).copy(camera);
    } else {
      if (!(this.eye instanceof OrthographicCamera)) this.eye = new OrthographicCamera();
      (this.eye as OrthographicCamera).copy(camera);
      const back = camera.far - camera.near + 1;
      this.eye.position.addScaledVector(camera.getWorldDirection(new Vector3()), -back);
      this.eye.near = camera.near + back;
      this.eye.far = camera.far + back;
    }
    this.eye.updateProjectionMatrix();
    this.eye.updateMatrixWorld();
    for (const control of this.controls) control.camera = this.eye;
  }

  draw(renderer: WebGLRenderer): void {
    if (!this.proxy) return;
    this.sync();
    this.ringGroup.scale.setScalar(this.ringRadius());
    if (this.ticks) this.ticks.scale.setScalar(this.ringRadius());
    const planes = renderer.clippingPlanes,
      autoClear = renderer.autoClear;
    const arrowMaterials = new Set<Material>();
    for (const control of this.controls)
      control.getHelper().traverse((object) => {
        if (object.visible && 'material' in object && object.material instanceof Material)
          arrowMaterials.add(object.material);
      });
    const saved = [...arrowMaterials].map((material) => ({
      material,
      depthTest: material.depthTest,
      depthFunc: material.depthFunc,
      depthWrite: material.depthWrite,
      transparent: material.transparent,
      opacity: material.opacity,
    }));
    try {
      renderer.clippingPlanes = [];
      renderer.autoClear = false;
      for (const material of arrowMaterials) {
        material.depthTest = true;
        material.depthFunc = LessEqualDepth;
        material.depthWrite = false;
      }
      renderer.render(this.layer, this.camera());
      this.ringGroup.visible = false;
      if (this.ticks) this.ticks.visible = false;
      for (const material of arrowMaterials) {
        material.depthFunc = GreaterDepth;
        material.transparent = true;
        material.opacity = 0.3;
      }
      if (arrowMaterials.size) renderer.render(this.layer, this.camera());
    } finally {
      this.ringGroup.visible = true;
      if (this.ticks) this.ticks.visible = true;
      for (const { material, depthTest, depthFunc, depthWrite, transparent, opacity } of saved)
        Object.assign(material, { depthTest, depthFunc, depthWrite, transparent, opacity });
      renderer.clippingPlanes = planes;
      renderer.autoClear = autoClear;
    }
  }

  private remove(): void {
    this.clearTicks();
    for (const control of this.controls) {
      control.detach();
      this.layer.remove(control.getHelper());
      control.dispose();
    }
    if (this.proxy) this.layer.remove(this.proxy);
    this.controls = [];
    this.activeDrag = undefined;
    this.proxy = undefined;
    this.current = undefined;
    this.ringDrag = undefined;
    this.ringPointer = undefined;
    this.setHoveredRing(undefined);
    this.onClearPreview();
    this.onBusyChange();
  }

  dispose(): void {
    this.cancelDrag();
    window.removeEventListener('keydown', this.onKey, true);
    window.removeEventListener('keyup', this.onKey, true);
    this.remove();
    this.rings.geometry.dispose();
    for (const material of this.rings.materials) material.dispose();
  }
}
