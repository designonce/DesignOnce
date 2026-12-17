// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A drawing layer that draws nothing and records what it is asked, for the Node tests.

import type { CameraState } from '../core/camera.ts';
import type { PointerInput } from '../core/input.ts';
import { pixelRay, project } from '../core/projection.ts';
import type { Vec3 } from '../core/vec3.ts';
import {
  type BoxFace,
  facesInBox,
  facesTouchingBox,
  PickScene,
  pickAt,
  pickRay,
  pickSurface,
  type ScreenBox,
  snapAt,
} from '../render/pick.ts';
import { pickReference, type ReferenceGizmo } from '../render/reference-gizmos.ts';
import type { ScanItem } from '../render/scene.ts';
import type { SectionDraw } from '../render/sections.ts';
import type { HandleClaim } from '../render/transform-input.ts';
import { type DisplayRow, displayStyles } from './display-layer.ts';
import type {
  InputHandler,
  InputResult,
  InstanceStyle,
  PortInput,
  RenderPort,
  ScanLabel,
  ViewerControls,
} from './port.ts';

type Click = Extract<PortInput, { type: 'click' }>;

/** A click as a test writes it: unset pointer fields and modifiers are a plain left click's. */
export type SentClick = Pick<Click, 'type' | 'x' | 'y' | 'clientX' | 'clientY'> & Partial<Click>;

export class FakeRenderer implements RenderPort {
  readonly calls: Array<[string, ...unknown[]]> = [];
  readonly picks = new PickScene();
  private readonly layers = new Map<string, { rows: readonly DisplayRow[]; capture: boolean }>();
  private readonly authored = new Map<
    string,
    { model: string; body: string; rows: InstanceStyle[] }
  >();
  setDisplayLayer(name: string, rows: readonly DisplayRow[] | null, capture: boolean): void {
    this.record('setDisplayLayer', name, rows, capture);
    if (rows)
      this.layers.set(name, {
        rows: rows.map((row) => ({ ...row, style: { ...row.style } })),
        capture,
      });
    else this.layers.delete(name);
    for (const { model, body, rows: original } of this.authored.values())
      this.applyStyles(model, body, original);
  }
  dropDisplayLayerRows(model: string): void {
    for (const [name, layer] of this.layers)
      this.layers.set(name, { ...layer, rows: layer.rows.filter((row) => row.model !== model) });
    this.record('dropDisplayLayerRows', model);
  }
  camera: CameraState | undefined;
  referenceUi: Parameters<NonNullable<RenderPort['setReferenceUi']>>[0] | undefined;
  setReferenceUi(state: Parameters<NonNullable<RenderPort['setReferenceUi']>>[0]): void {
    this.referenceUi = state;
  }
  /** Absent, as a port without an assembly tree has it, until a test sets it to count refreshes. */
  declare refreshAssemblyTree?: () => void;
  setTreeHover(): void {}
  disposed = false;
  private input: InputHandler = () => ({ consumed: false });
  private sections: readonly SectionDraw[] = [];
  private referenceCandidates: readonly ReferenceGizmo[] = [];
  setReferenceCandidates(gizmos: readonly ReferenceGizmo[]): void {
    this.referenceCandidates = gizmos;
    this.record('setReferenceCandidates', gizmos);
  }
  moveReference: ((name: string, origin: Vec3, normal: Vec3) => void) | undefined;
  handleClaim: HandleClaim | undefined;
  private handlePointer: number | undefined;
  probeHandle(): readonly HandleClaim[] {
    return this.handleClaim ? [this.handleClaim] : [];
  }
  beginHandle(claim: HandleClaim, input: PointerInput): void {
    this.handlePointer = input.id;
    this.record('beginHandle', claim.id);
  }
  updateHandle(input: PointerInput): void {
    if (input.id === this.handlePointer) this.record('updateHandle', input.id);
  }
  endHandle(input: PointerInput, cancel: boolean): void {
    if (input.id !== this.handlePointer) return;
    this.handlePointer = undefined;
    this.record('endHandle', cancel);
  }
  cancelHandle(): boolean {
    if (this.handlePointer === undefined) return false;
    this.handlePointer = undefined;
    this.record('endHandle', true);
    return true;
  }
  setReferenceGizmos(gizmos: readonly ReferenceGizmo[]): void {
    this.record('setReferenceGizmos', gizmos);
  }
  onReferenceMove(handler: (name: string, origin: Vec3, normal: Vec3) => void): void {
    this.moveReference = handler;
  }
  pickReference(state: CameraState, x: number, y: number): string | null {
    return pickReference(this.referenceCandidates, state, x, y, this.rect());
  }
  width = 400;
  height = 300;

  private record(name: string, ...args: unknown[]): void {
    this.calls.push([name, ...args]);
  }

  /** The calls of one kind, for assertions. */
  of(name: string): unknown[][] {
    return this.calls.filter((c) => c[0] === name).map((c) => c.slice(1));
  }

  applyChanges(...args: Parameters<RenderPort['applyChanges']>): void {
    this.picks.updateBody(args[0]);
    this.record('applyChanges', ...args);
  }
  setStyles(model: string, body: string, instances: InstanceStyle[]): void {
    this.authored.set(JSON.stringify([model, body]), {
      model,
      body,
      rows: instances.map((row) => ({ ...row, duration: 0 })),
    });
    this.applyStyles(model, body, instances);
  }
  private applyStyles(model: string, body: string, original: InstanceStyle[]): void {
    const instances = displayStyles(
      model,
      original,
      [...this.layers.values()].map((layer) => layer.rows),
    );
    this.picks.setInstances(
      model,
      body,
      instances.map((i) => ({
        ...i,
        drawn: i.face.visible && (i.face.opacity ?? 1) > 0 && i.face.surface !== 'wireframe',
        excludedFaces: i.faces
          .filter(
            ({ style }) =>
              style.visible === false || style.opacity === 0 || style.surface === 'wireframe',
          )
          .map(({ id }) => id),
      })),
    );
    this.record('setStyles', model, body, instances);
  }
  removeBody(...args: Parameters<RenderPort['removeBody']>): void {
    this.authored.delete(JSON.stringify(args));
    this.picks.removeBody(...args);
    this.record('removeBody', ...args);
  }
  setHiddenEdges(on: boolean): void {
    this.record('setHiddenEdges', on);
  }
  setCamera(state: CameraState): void {
    this.camera = state;
  }
  setBackground(color: string, transparent = false): void {
    this.record('setBackground', transparent ? 'transparent' : color);
  }
  viewerControls: ViewerControls | undefined;
  setViewerControls(options: ViewerControls): void {
    this.viewerControls = options;
    const { ruler, rulerUnit, grid, upAxis } = options;
    this.record('setViewerControls', { ruler, rulerUnit, grid, upAxis });
  }
  setViewCube(on: boolean): void {
    this.record('setViewCube', on);
  }
  setTheme(theme: 'light' | 'dark'): void {
    this.record('setTheme', theme);
  }
  onThemeRequest(): void {}
  setInspector(): void {}
  private measuring = false;
  private measureChanged: (on: boolean) => void = () => {};
  setMeasure(on: boolean): void {
    if (!on) this.setMeasureActive(false);
    this.record('setMeasure', on);
  }
  setMeasureActive(on: boolean): void {
    if (this.measuring === on) return;
    this.measuring = on;
    this.measureChanged(on);
  }
  isMeasureActive(): boolean {
    return this.measuring;
  }
  setMeasureSelection(
    entities: readonly import('../ui/measurement-data.ts').MeasuredEntity[],
    force = false,
  ): void {
    this.record('setMeasureSelection', entities, force);
  }
  onMeasureClear(): void {}
  cancelMeasure(): boolean {
    if (!this.measuring) return false;
    this.setMeasureActive(false);
    return true;
  }
  onMeasureActive(handler: (on: boolean) => void): void {
    this.measureChanged = handler;
  }
  setOverlay(...args: Parameters<RenderPort['setOverlay']>): void {
    this.record('setOverlay', ...args);
  }
  sectionUi?: import('./section-ui.ts').SectionUi;
  setSectionUi(host: import('./section-ui.ts').SectionUi): void {
    this.sectionUi = host;
  }
  refreshSectionUi(open = false): void {
    this.record('refreshSectionUi', open);
  }
  pressSection?: (index: number) => void;
  onSectionPress(handler: (index: number) => void): void {
    this.pressSection = handler;
  }

  /** What a section handle's move would call, for tests. */
  moveSection: Parameters<NonNullable<RenderPort['onSectionMove']>>[0] | undefined;
  onSectionMove(handler: NonNullable<typeof this.moveSection>): void {
    this.moveSection = handler;
  }
  setSections(...args: Parameters<NonNullable<RenderPort['setSections']>>): void {
    this.sections = args[0];
    this.record('setSections', args[0]);
  }
  setSection(plane: readonly number[] | null): void {
    this.sections = plane
      ? [{ plane, models: null, cap: null, keepEdges: false, show: false, outline: null }]
      : [];
    this.record('setSection', plane);
  }
  private keeps(model: string, point: readonly number[]): boolean {
    const sections = this.sections.filter((s) => s.models === null || s.models.includes(model));
    if (sections.some((s) => s.sliceOnly)) return false;
    const keeps = (s: SectionDraw) =>
      s.plane[0] * point[0] + s.plane[1] * point[1] + s.plane[2] * point[2] >= s.plane[3] - 1e-6;
    const union = sections.filter((s) => s.union);
    return (
      sections.filter((s) => !s.union).every(keeps) && (union.length === 0 || union.some(keeps))
    );
  }
  setOrbitRings(point: [number, number, number] | null): void {
    this.record('setOrbitRings', point);
  }
  rect() {
    return { left: 0, top: 0, width: this.width, height: this.height };
  }
  pickAt(state: CameraState, clientX: number, clientY: number) {
    return pickAt(this.picks, state, clientX, clientY, this.rect());
  }
  pickSurface(state: CameraState, clientX: number, clientY: number) {
    return pickSurface(this.picks, state, clientX, clientY, this.rect(), (model, point) =>
      this.keeps(model, point),
    );
  }
  snapAt(state: CameraState, clientX: number, clientY: number, radius: number) {
    return snapAt(this.picks, state, clientX, clientY, radius, this.rect(), (model, point) =>
      this.keeps(model, point),
    );
  }
  pickRay(origin: [number, number, number], direction: [number, number, number]) {
    return pickRay(this.picks, origin, direction);
  }
  facesInBox(state: CameraState, box: ScreenBox) {
    return facesInBox(this.picks, state, box, this.rect(), (model, point) =>
      this.keeps(model, point),
    );
  }
  facesTouchingBox(state: CameraState, box: ScreenBox): BoxFace[] {
    return facesTouchingBox(this.picks, state, box, this.rect(), (model, point) =>
      this.keeps(model, point),
    );
  }
  visibleFaces(state: CameraState, box: ScreenBox, faces: readonly BoxFace[]): BoxFace[] {
    const seen = new Set<string>();
    const size = { width: this.width, height: this.height };
    for (const face of faces) {
      const placed = this.picks.instance(face.model, face.instance);
      const mesh = placed?.body.faces.get(face.id);
      if (!placed || !mesh) continue;
      const at = (index: number): [number, number, number] => {
        const p = mesh.positions,
          i = mesh.triangles[index] * 3,
          m = placed.matrix;
        return [0, 1, 2].map(
          (row) => m[row] * p[i] + m[row + 4] * p[i + 1] + m[row + 8] * p[i + 2] + m[row + 12],
        ) as [number, number, number];
      };
      for (
        let t = 0;
        t < mesh.triangles.length &&
        !seen.has(`${face.model}\u0000${face.instance}\u0000${face.id}`);
        t += 3
      ) {
        const a = at(t),
          b = at(t + 1),
          c = at(t + 2);
        for (let i = 0; i < 4; i++)
          for (let j = 0; j < 4; j++) {
            const u = (i + 0.5) / 4,
              v = ((j + 0.5) / 4) * (1 - u);
            const point = a.map((x, k) => x * (1 - u - v) + b[k] * u + c[k] * v) as [
              number,
              number,
              number,
            ];
            if (!this.keeps(face.model, point)) continue;
            const p = project(state, size, point);
            if (p.x < box.left || p.x > box.right || p.y < box.top || p.y > box.bottom) continue;
            const ray = pixelRay(state, size, p.x, p.y);
            const origin: [number, number, number] =
              state.projection === 'perspective'
                ? ray.origin
                : (ray.origin.map((value, k) => value - 1e5 * ray.direction[k]) as [
                    number,
                    number,
                    number,
                  ]);
            const first = pickRay(this.picks, origin, ray.direction).find((h) =>
              this.keeps(h.model, h.point),
            );
            if (
              first?.model === face.model &&
              first.instance === face.instance &&
              first.id === face.id
            )
              seen.add(`${face.model}\u0000${face.instance}\u0000${face.id}`);
          }
      }
    }
    return faces.filter((f) => seen.has(`${f.model}\u0000${f.instance}\u0000${f.id}`));
  }
  setSectionHandleHover(color: string): void {
    this.record('setSectionHandleHover', color);
  }
  setSelectionLook(...args: Parameters<NonNullable<RenderPort['setSelectionLook']>>): void {
    this.record('setSelectionLook', ...args);
  }
  setHover(face: { model: string; path: string; faceId: string } | null, color: string): void {
    this.record('setHover', face, color);
  }
  setBoxPreview(faces: readonly BoxFace[] | null, color: string): void {
    this.record('setBoxPreview', faces, color);
  }
  setSelectionBox(box: ScreenBox | null): void {
    this.record('setSelectionBox', box);
  }
  async capture(_options?: Parameters<RenderPort['capture']>[0]): Promise<Blob> {
    return new Blob([], { type: 'image/png' });
  }
  three(): Record<string, unknown> {
    return { scene: null, camera: null, renderer: null };
  }
  onInput(handler: InputHandler): void {
    this.input = handler;
  }
  /**
   * Sends input as the canvas would. Two overloads, not one `PortInput | SentClick` parameter: the
   * optional fields of `SentClick` make tsc treat them as discriminants, and a test's pointer event
   * with a union `type` then has too many combinations to match `PortInput`.
   */
  send(input: PortInput): InputResult;
  send(input: SentClick): InputResult;
  send(input: PortInput | SentClick): InputResult {
    if (input.type === 'click')
      return this.input({
        ...input,
        id: input.id ?? 1,
        device: input.device ?? 'mouse',
        button: input.button ?? 0,
        buttons: input.buttons ?? 1,
        shiftKey: input.shiftKey ?? false,
        ctrlKey: input.ctrlKey ?? false,
        altKey: input.altKey ?? false,
        metaKey: input.metaKey ?? false,
      });
    return this.input(input);
  }
  startScan(
    kind: 'capture' | 'inspect',
    items: readonly ScanItem[],
    edgeColor: string,
    label: ScanLabel | null,
  ): void {
    this.record('startScan', kind, items, edgeColor, label);
  }
  moveScan(position: number): void {
    this.record('moveScan', position);
  }
  endScan(): void {
    this.record('endScan');
  }
  showScanLabel(kind: 'capture' | 'inspect', label: ScanLabel | null): void {
    this.record('showScanLabel', kind, label);
  }
  showStatusLabel(label: ScanLabel | null): void {
    this.record('showStatusLabel', label);
  }
  /** The animation steps asked for; `tick` runs them. */
  readonly steps: Array<(now: number) => boolean> = [];
  animate(step: (now: number) => boolean): void {
    this.steps.push(step);
  }
  /** Runs each animation step at `now`, keeping those that go on. */
  tick(now: number): void {
    const running = this.steps.splice(0);
    for (const step of running) if (step(now)) this.steps.push(step);
  }
  redraw(): void {}
  dispose(): void {
    this.disposed = true;
  }
}
