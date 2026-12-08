// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from './errors.ts';
import { namedView } from './navigation.ts';
import { toVec3, Vec3, type Vec3Input } from './vec3.ts';
import type { Box, Vec3Like, ViewName } from './views.ts';

/** Anything a camera can fit to: a model, a node, an instance, a selection. */
export type FitTarget = { bounds(): Box | null };

/** What a live camera asks of its viewer. A detached camera has none. */
export type CameraHost = {
  /** The bounds of a fit target, or of everything shown; `null` when nothing is shown. */
  bounds(target?: FitTarget): Box | null;
  /** Width divided by height of the picture. */
  aspect(): number;
  upAxis(): 'z' | 'y';
  /** Called after every change of the camera. */
  changed(): void;
};

/** Values `set` and the constructor take. */
export type CameraValues = {
  position?: Vec3Input;
  target?: Vec3Input;
  up?: Vec3Input;
  height?: number;
  projection?: 'orthographic' | 'perspective';
  fov?: number;
  filmGauge?: number;
  filmOffset?: number;
  viewOffset?: ViewOffset;
};

/** The subwindow of a full image, in pixels (Three.js view-offset convention). */
export type ViewOffset = {
  fullWidth: number;
  fullHeight: number;
  x: number;
  y: number;
  width: number;
  height: number;
};
/** Orthographic JSON keeps its original four fields. */
export type CameraJson = {
  position: Vec3Like;
  target: Vec3Like;
  up: Vec3Like;
  height: number;
  projection?: 'perspective';
  fov?: number;
  filmGauge?: number;
  filmOffset?: number;
  viewOffset?: ViewOffset;
  distance?: number;
};
/** Cinema's `CameraState`: what the drawing layer needs. Perspective requires fov, filmGauge and distance at runtime. */
export type CameraState = {
  direction: Vec3Like;
  up: Vec3Like;
  target: Vec3Like;
  height: number;
  projection?: 'orthographic' | 'perspective';
  fov?: number;
  filmGauge?: number;
  filmOffset?: number;
  viewOffset?: ViewOffset;
  distance?: number;
};

/** A fit shows the bounding sphere's radius times this, over the shorter side of the picture. */
const FIT_SPHERE = 2.3;
/** The smallest radius a fit uses, in mm, so a point or an empty box still gives a view. */
const MIN_FIT_RADIUS = 0.1;

/**
 * A view with a target, direction, up direction and target-plane height in mm.
 * `viewer.camera` is live; `new Camera(...)` makes a detached camera.
 */
export class Camera {
  private host: CameraHost | null = null;
  private notificationsPaused = false;
  /** Increases once for each observable camera mutation. */
  private changeVersion = 0;
  get revision(): number {
    return this.changeVersion;
  }
  private dir: [number, number, number] = [0, 1, 0];
  private targetValue = new Vec3(0, 0, 0);
  private upValue = new Vec3(0, 0, 1);
  private heightValue = 100;
  private fitted = 100;
  private projectionValue: 'orthographic' | 'perspective' = 'orthographic';
  private fovValue = 50;
  private filmGaugeValue = 35;
  private filmOffsetValue = 0;
  private viewOffsetValue: ViewOffset | undefined;
  private eyeDistance = 100 / (2 * Math.tan((50 * Math.PI) / 360));
  private pending: { view?: ViewName; fit?: false | FitTarget } | null = null;

  constructor(options: CameraValues & { view?: ViewName; fit?: false | FitTarget } = {}) {
    this.targetValue.onChange = () => this.changed();
    this.upValue.onChange = () => this.changed();
    this.set(options);
    if (options.view !== undefined || options.fit !== undefined) {
      this.pending = { view: options.view, fit: options.fit };
    }
  }

  /** Connects the camera to a viewer; a view or fit given to the constructor is applied now. */
  attach(host: CameraHost): this {
    this.host = host;
    const pending = this.pending;
    this.pending = null;
    if (pending?.view) {
      this.setView(pending.view, { fit: pending.fit });
    } else if (pending?.fit !== undefined && pending.fit !== false) {
      this.fit(pending.fit);
    }
    return this;
  }

  private changed(): void {
    if (!this.notificationsPaused) {
      this.changeVersion++;
      this.host?.changed();
    }
  }

  /** Selects the projection without changing the visible height at the target. */
  get projection(): 'orthographic' | 'perspective' {
    return this.projectionValue;
  }
  set projection(value: 'orthographic' | 'perspective') {
    if (value !== 'orthographic' && value !== 'perspective')
      throw invalid('projection', 'needs orthographic or perspective');
    if (value === this.projectionValue) return;
    const height = this.height;
    if (value === 'perspective')
      this.eyeDistance = height / (2 * Math.tan((this.fovValue * Math.PI) / 360));
    else this.heightValue = height;
    this.projectionValue = value;
    this.changed();
  }

  /** Vertical field of view in degrees. Changing it keeps the eye fixed. */
  get fov(): number {
    return this.fovValue;
  }
  set fov(value: number) {
    if (!(Number.isFinite(value) && value > 0 && value < 180))
      throw invalid('fov', 'needs degrees between 0 and 180');
    this.fovValue = value;
    this.changed();
  }
  get filmGauge(): number {
    return this.filmGaugeValue;
  }
  set filmGauge(value: number) {
    if (!(Number.isFinite(value) && value > 0))
      throw invalid('filmGauge', 'needs a number above 0');
    this.filmGaugeValue = value;
    this.changed();
  }
  get filmOffset(): number {
    return this.filmOffsetValue;
  }
  set filmOffset(value: number) {
    if (!Number.isFinite(value)) throw invalid('filmOffset', 'needs a finite number');
    this.filmOffsetValue = value;
    this.changed();
  }
  /** Uses the larger film axis, as in Three.js. Pass the full image aspect for a detached photo camera. */
  setFocalLength(mm: number, aspect = this.filmAspect()): this {
    if (!(Number.isFinite(mm) && mm > 0)) throw invalid('focalLength', 'needs a number above 0');
    if (!(Number.isFinite(aspect) && aspect > 0))
      throw invalid('aspect', 'needs a finite number above 0');
    this.fov = (360 / Math.PI) * Math.atan(this.filmGaugeValue / Math.max(1, aspect) / (2 * mm));
    return this;
  }
  /** Reads the focal length at the supplied full image aspect, or the current view aspect. */
  getFocalLength(aspect = this.filmAspect()): number {
    if (!(Number.isFinite(aspect) && aspect > 0))
      throw invalid('aspect', 'needs a finite number above 0');
    return (
      this.filmGaugeValue / Math.max(1, aspect) / (2 * Math.tan((this.fovValue * Math.PI) / 360))
    );
  }
  private filmAspect(): number {
    return this.viewOffsetValue
      ? this.viewOffsetValue.fullWidth / this.viewOffsetValue.fullHeight
      : (this.host?.aspect() ?? 1);
  }
  get viewOffset(): ViewOffset | undefined {
    return this.viewOffsetValue && { ...this.viewOffsetValue };
  }
  setViewOffset(
    fullWidth: number,
    fullHeight: number,
    x: number,
    y: number,
    width: number,
    height: number,
  ): this {
    if (
      ![fullWidth, fullHeight, x, y, width, height].every(Number.isFinite) ||
      fullWidth <= 0 ||
      fullHeight <= 0 ||
      x < 0 ||
      y < 0 ||
      width <= 0 ||
      height <= 0 ||
      x + width > fullWidth ||
      y + height > fullHeight
    )
      throw invalid('viewOffset', 'needs a positive subwindow inside the full image');
    this.viewOffsetValue = { fullWidth, fullHeight, x, y, width, height };
    this.changed();
    return this;
  }
  clearViewOffset(): this {
    this.viewOffsetValue = undefined;
    this.changed();
    return this;
  }

  /** The distance from the target at which nothing shown is behind the camera. */
  private distance(): number {
    const box = this.host?.bounds() ?? null;
    if (!box) {
      return this.heightValue;
    }
    const c = box.min.map((v, i) => (v + box.max[i]) / 2);
    const radius = Math.hypot(...box.max.map((v, i) => (v - box.min[i]) / 2));
    const t = this.targetValue;
    return radius + Math.hypot(t.x - c[0], t.y - c[1], t.z - c[2]) + 1;
  }

  /** The camera position. Setting it also changes eye distance in perspective, but only direction in orthographic. */
  get position(): Vec3 {
    const d = this.projectionValue === 'perspective' ? this.eyeDistance : this.distance();
    const t = this.targetValue;
    const p = new Vec3(t.x - this.dir[0] * d, t.y - this.dir[1] * d, t.z - this.dir[2] * d);
    p.onChange = () => this.lookFrom(p.toArray());
    return p;
  }

  set position(value: Vec3Input) {
    this.lookFrom(toVec3(value, 'position').toArray());
  }

  private lookFrom(p: Vec3Like): void {
    const t = this.targetValue;
    const v: [number, number, number] = [t.x - p[0], t.y - p[1], t.z - p[2]];
    const length = Math.hypot(...v);
    if (this.projectionValue === 'perspective' && !(length > 0))
      throw invalid('position', 'must differ from target');
    if (length > 0) {
      if (this.projectionValue === 'perspective') this.eyeDistance = length;
      this.dir = [v[0] / length, v[1] / length, v[2] / length];
      this.changed();
    }
  }

  /** The point at the middle of the picture. */
  get target(): Vec3 {
    return this.targetValue;
  }

  set target(value: Vec3Input) {
    this.targetValue.copy(toVec3(value, 'target'));
  }

  /** The direction that is up in the picture. */
  get up(): Vec3 {
    return this.upValue;
  }

  set up(value: Vec3Input) {
    this.upValue.copy(toVec3(value, 'up'));
  }

  /** The visible height in mm. Changing it zooms. */
  get height(): number {
    return this.projectionValue === 'perspective'
      ? 2 * this.eyeDistance * Math.tan((this.fovValue * Math.PI) / 360)
      : this.heightValue;
  }

  set height(value: number) {
    if (!(Number.isFinite(value) && value > 0)) {
      throw invalid('height', 'needs a number above 0');
    }
    if (this.projectionValue === 'perspective')
      this.eyeDistance = value / (2 * Math.tan((this.fovValue * Math.PI) / 360));
    else this.heightValue = value;
    this.changed();
  }

  /** The fitted target-plane height divided by the current height; 1 after a fit. */
  get zoom(): number {
    return this.fitted / this.height;
  }

  set zoom(value: number) {
    if (!(Number.isFinite(value) && value > 0))
      throw invalid('zoom', 'needs a finite number above 0');
    this.height = this.fitted / value;
  }

  /** Points the camera at `point`, keeping its place, as Three.js's `lookAt` does. */
  lookAt(point: Vec3Input): this {
    const p = this.position.toArray();
    this.targetValue.onChange = null;
    this.targetValue.copy(toVec3(point, 'point'));
    this.targetValue.onChange = () => this.changed();
    this.lookFrom(p);
    return this;
  }

  /** Turns to a named view. Fits everything unless `fit` is `false` or names what to fit. */
  setView(name: ViewName, options: { fit?: false | FitTarget } = {}): this {
    const view = namedView(name, this.host?.upAxis() ?? 'z');
    this.dir = [...view.direction];
    this.upValue.onChange = null;
    this.upValue.copy(view.up);
    this.upValue.onChange = () => this.changed();
    if (options.fit === false) {
      this.changed();
      return this;
    }
    return this.fit(options.fit);
  }

  /** Sets the camera state, including projection and lens fields, as one change. The optional fitted height keeps a full linked copy's zoom baseline. */
  setState(state: CameraState, fittedHeight?: number): this {
    if (fittedHeight !== undefined && !(Number.isFinite(fittedHeight) && fittedHeight > 0))
      throw invalid('fittedHeight', 'needs a finite number above 0');
    const length = Math.hypot(...state.direction);
    if (!(Number.isFinite(length) && length > 0))
      throw invalid('direction', 'needs a nonzero finite direction');
    toVec3(state.up, 'up');
    toVec3(state.target, 'target');
    if (!(Number.isFinite(state.height) && state.height > 0))
      throw invalid('height', 'needs a number above 0');
    if (
      state.projection !== undefined &&
      state.projection !== 'orthographic' &&
      state.projection !== 'perspective'
    )
      throw invalid('projection', 'needs orthographic or perspective');
    if (state.projection === 'perspective') {
      if (state.fov === undefined || state.filmGauge === undefined || state.distance === undefined)
        throw invalid('camera', 'perspective state needs fov, filmGauge and distance');
      if (!(Number.isFinite(state.distance) && state.distance > 0))
        throw invalid('distance', 'needs a finite number above 0');
    }
    if (
      state.fov !== undefined &&
      !(Number.isFinite(state.fov) && state.fov > 0 && state.fov < 180)
    )
      throw invalid('fov', 'needs degrees between 0 and 180');
    if (state.filmGauge !== undefined && !(Number.isFinite(state.filmGauge) && state.filmGauge > 0))
      throw invalid('filmGauge', 'needs a finite number above 0');
    if (state.filmOffset !== undefined && !Number.isFinite(state.filmOffset))
      throw invalid('filmOffset', 'needs a finite number');
    if (state.viewOffset !== undefined) {
      const v = state.viewOffset;
      if (
        ![v.fullWidth, v.fullHeight, v.x, v.y, v.width, v.height].every(Number.isFinite) ||
        v.fullWidth <= 0 ||
        v.fullHeight <= 0 ||
        v.x < 0 ||
        v.y < 0 ||
        v.width <= 0 ||
        v.height <= 0 ||
        v.x + v.width > v.fullWidth ||
        v.y + v.height > v.fullHeight
      )
        throw invalid('viewOffset', 'needs a positive subwindow inside the full image');
    }
    if (fittedHeight !== undefined) this.fitted = fittedHeight;
    this.notificationsPaused = true;
    try {
      this.projection = state.projection ?? 'orthographic';
      if (state.fov !== undefined) this.fov = state.fov;
      if (state.filmGauge !== undefined) this.filmGauge = state.filmGauge;
      if (state.filmOffset !== undefined) this.filmOffset = state.filmOffset;
      if (state.viewOffset !== undefined)
        this.setViewOffset(
          ...[
            state.viewOffset.fullWidth,
            state.viewOffset.fullHeight,
            state.viewOffset.x,
            state.viewOffset.y,
            state.viewOffset.width,
            state.viewOffset.height,
          ],
        );
      else this.viewOffsetValue = undefined;
      this.dir = [
        state.direction[0] / length,
        state.direction[1] / length,
        state.direction[2] / length,
      ];
      this.upValue.onChange = null;
      this.targetValue.onChange = null;
      this.upValue.copy(state.up);
      this.targetValue.copy(state.target);
      this.upValue.onChange = () => this.changed();
      this.targetValue.onChange = () => this.changed();
      this.height = state.height;
      if (state.projection === 'perspective') this.eyeDistance = state.distance as number;
    } finally {
      this.notificationsPaused = false;
    }
    this.changed();
    return this;
  }

  /** Fits the bounding sphere inside the picture, including a cropped or shifted picture. */
  fit(target?: FitTarget): this {
    const fitted = this.fitFor(target);
    if (!fitted) {
      return this;
    }
    this.targetValue.onChange = null;
    this.targetValue.copy(fitted.target);
    this.targetValue.onChange = () => this.changed();
    this.fitted = fitted.height;
    this.height = fitted.height;
    return this;
  }

  /**
   * The view `fit` would give without changing the camera. Its picture centre crosses the box's
   * centre at the target's depth; the bounding sphere fits with room around it. `null` when empty.
   */
  fittedState(target?: FitTarget): CameraState | null {
    const fitted = this.fitFor(target);
    return (
      fitted && {
        ...cameraState(this),
        ...fitted,
        ...(this.projectionValue === 'perspective'
          ? { distance: fitted.height / (2 * Math.tan((this.fovValue * Math.PI) / 360)) }
          : {}),
      }
    );
  }

  private fitFor(target?: FitTarget): { target: Vec3Like; height: number } | null {
    const box = target ? target.bounds() : (this.host?.bounds() ?? null);
    if (!box) {
      return null;
    }
    const aspect = this.viewOffsetValue
      ? this.viewOffsetValue.fullWidth / this.viewOffsetValue.fullHeight
      : (this.host?.aspect() ?? 1);
    const centre = [0, 1, 2].map((k) => (box.min[k] + box.max[k]) / 2) as [number, number, number];
    const radius = Math.max(
      Math.hypot(...[0, 1, 2].map((k) => box.max[k] - box.min[k])) / 2,
      MIN_FIT_RADIUS,
    );
    if (this.projectionValue === 'perspective') {
      const half = Math.tan((this.fovValue * Math.PI) / 360);
      const offset = this.viewOffsetValue;
      const x0 = offset ? -1 + (2 * offset.x) / offset.fullWidth : -1;
      const x1 = offset ? -1 + (2 * (offset.x + offset.width)) / offset.fullWidth : 1;
      const y0 = offset ? -1 + (2 * offset.y) / offset.fullHeight : -1;
      const y1 = offset ? -1 + (2 * (offset.y + offset.height)) / offset.fullHeight : 1;
      const shift = this.filmOffsetValue / (this.filmGaugeValue * Math.min(1, aspect));
      const left = x0 * half * aspect + shift;
      const right = x1 * half * aspect + shift;
      const bottom = -y1 * half;
      const top = -y0 * half;
      const midX = (left + right) / 2;
      const midY = (bottom + top) / 2;
      const inward = Math.min(
        (midX - left) / Math.hypot(1, left),
        (right - midX) / Math.hypot(1, right),
        (midY - bottom) / Math.hypot(1, bottom),
        (top - midY) / Math.hypot(1, top),
      );
      const distance = ((FIT_SPHERE / 2) * radius) / inward;
      const up = orthogonalUp(this.dir, this.upValue.toArray());
      const direction = this.dir;
      const viewRight = [
        direction[1] * up[2] - direction[2] * up[1],
        direction[2] * up[0] - direction[0] * up[2],
        direction[0] * up[1] - direction[1] * up[0],
      ];
      return {
        target: [0, 1, 2].map(
          (i) => centre[i] - distance * (midX * viewRight[i] + midY * up[i]),
        ) as [number, number, number],
        height: 2 * distance * half,
      };
    }
    return { target: centre, height: (FIT_SPHERE * radius) / Math.min(1, aspect) };
  }

  /** Sets several values at once. */
  set(values: CameraValues): this {
    if (values.target !== undefined) {
      this.target = values.target;
    }
    if (values.up !== undefined) {
      this.up = values.up;
    }
    if (values.filmGauge !== undefined) this.filmGauge = values.filmGauge;
    if (values.fov !== undefined) this.fov = values.fov;
    if (values.projection !== undefined) this.projection = values.projection;
    if (values.height !== undefined) this.height = values.height;
    if (values.filmOffset !== undefined) this.filmOffset = values.filmOffset;
    if (values.viewOffset !== undefined) {
      const v = values.viewOffset;
      this.setViewOffset(v.fullWidth, v.fullHeight, v.x, v.y, v.width, v.height);
    }
    if (values.position !== undefined) {
      this.position = values.position;
    }
    return this;
  }

  /** A detached copy. */
  clone(): Camera {
    const copy = new Camera().copy(this);
    copy.pending = this.pending && { ...this.pending };
    return copy;
  }

  /** Takes another camera's view. */
  copy(other: Camera): this {
    this.notificationsPaused = true;
    try {
      this.dir = [...other.dir];
      this.fitted = other.fitted;
      this.projectionValue = other.projectionValue;
      this.fovValue = other.fovValue;
      this.filmGaugeValue = other.filmGaugeValue;
      this.filmOffsetValue = other.filmOffsetValue;
      this.viewOffsetValue = other.viewOffset;
      this.eyeDistance = other.eyeDistance;
      this.targetValue.copy(other.targetValue);
      this.upValue.copy(other.upValue);
      this.height = other.height;
    } finally {
      this.notificationsPaused = false;
    }
    this.changed();
    return this;
  }

  toJSON(): CameraJson {
    return {
      position: this.position.toArray(),
      target: this.targetValue.toArray(),
      up: this.upValue.toArray(),
      height: this.height,
      ...(this.projectionValue === 'perspective'
        ? {
            projection: 'perspective' as const,
            fov: this.fovValue,
            filmGauge: this.filmGaugeValue,
            filmOffset: this.filmOffsetValue,
            distance: this.eyeDistance,
            ...(this.viewOffsetValue ? { viewOffset: this.viewOffset } : {}),
          }
        : {}),
    };
  }

  static fromJSON(json: CameraJson): Camera {
    if (json.projection === 'perspective') {
      if (
        json.fov === undefined ||
        json.filmGauge === undefined ||
        !(Number.isFinite(json.distance) && (json.distance ?? 0) > 0)
      )
        throw invalid('camera', 'perspective JSON needs fov, filmGauge and positive distance');
      const target = toVec3(json.target, 'target');
      const position = toVec3(json.position, 'position');
      const distance = json.distance ?? 0;
      if (
        Math.abs(Math.hypot(...position.map((v, i) => v - target[i])) - distance) >
        1e-7 * distance
      )
        throw invalid('distance', 'does not match position');
    }
    return new Camera({
      target: json.target,
      up: json.up,
      height: json.height,
      position: json.position,
      projection: json.projection,
      fov: json.fov,
      filmGauge: json.filmGauge,
      filmOffset: json.filmOffset,
      viewOffset: json.viewOffset,
    });
  }

  /** @internal The view direction. */
  get direction(): Vec3Like {
    return this.dir;
  }
}

/** Cinema's `CameraState` of a camera. */
export function cameraState(camera: Camera): CameraState {
  return {
    direction: camera.direction,
    up: orthogonalUp(camera.direction, camera.up.toArray()),
    target: camera.target.toArray(),
    height: camera.height,
    ...(camera.projection === 'perspective'
      ? {
          projection: 'perspective' as const,
          distance: Math.hypot(...camera.position.toArray().map((v, i) => v - camera.target[i])),
          fov: camera.fov,
          filmGauge: camera.filmGauge,
          filmOffset: camera.filmOffset,
          ...(camera.viewOffset ? { viewOffset: camera.viewOffset } : {}),
        }
      : {}),
  };
}

/** `up` made at right angles to `direction`. */
function orthogonalUp(direction: Vec3Like, up: Vec3Like): [number, number, number] {
  const length = Math.hypot(direction[0], direction[1], direction[2]) || 1;
  const d = [direction[0] / length, direction[1] / length, direction[2] / length];
  const along = up[0] * d[0] + up[1] * d[1] + up[2] * d[2];
  const u = [up[0] - d[0] * along, up[1] - d[1] * along, up[2] - d[2] * along];
  const size = Math.hypot(u[0], u[1], u[2]) || 1;
  return [u[0] / size, u[1] / size, u[2] / size];
}
