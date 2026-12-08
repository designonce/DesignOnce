// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A drawing layer that draws nothing and records what it is asked, for the Node tests.

import type { CameraState } from '../core/camera.ts';
import { facesInBox, PickScene, pickAt, pickRay, type ScreenBox } from '../render/pick.ts';
import type { PortInput, RenderPort, ViewerControls } from './port.ts';

export class FakeRenderer implements RenderPort {
  readonly calls: Array<[string, ...unknown[]]> = [];
  readonly picks = new PickScene();
  camera: CameraState | undefined;
  disposed = false;
  private input: (input: PortInput) => void = () => {};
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
  setStyles(...args: Parameters<RenderPort['setStyles']>): void {
    const [model, body, instances] = args;
    this.picks.setInstances(
      model,
      body,
      instances.map((i) => ({ ...i, drawn: i.face.visible && (i.face.opacity ?? 1) > 0 })),
    );
    this.record('setStyles', ...args);
  }
  removeBody(...args: Parameters<RenderPort['removeBody']>): void {
    this.picks.removeBody(...args);
    this.record('removeBody', ...args);
  }
  setHiddenEdges(on: boolean): void {
    this.record('setHiddenEdges', on);
  }
  setCamera(state: CameraState): void {
    this.camera = state;
  }
  setBackground(color: string): void {
    this.record('setBackground', color);
  }
  setViewerControls(options: ViewerControls): void {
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
  setMeasure(on: boolean): void {
    this.record('setMeasure', on);
  }
  setOverlay(...args: Parameters<RenderPort['setOverlay']>): void {
    this.record('setOverlay', ...args);
  }
  /** What a section handle's move would call, for tests. */
  moveSection: ((index: number, plane: number[]) => void) | undefined;
  onSectionMove(handler: (index: number, plane: number[]) => void): void {
    this.moveSection = handler;
  }
  setSections(...args: Parameters<NonNullable<RenderPort['setSections']>>): void {
    this.record('setSections', ...args);
  }
  setSection(plane: readonly number[] | null): void {
    this.record('setSection', plane);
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
  pickRay(origin: [number, number, number], direction: [number, number, number]) {
    return pickRay(this.picks, origin, direction);
  }
  facesInBox(state: CameraState, box: ScreenBox) {
    return facesInBox(this.picks, state, box, this.rect());
  }
  setSelectionBox(box: ScreenBox | null): void {
    this.record('setSelectionBox', box);
  }
  async capture(): Promise<Blob> {
    return new Blob([], { type: 'image/png' });
  }
  three(): Record<string, unknown> {
    return { scene: null, camera: null, renderer: null };
  }
  onInput(handler: (input: PortInput) => void): void {
    this.input = handler;
  }
  /** Sends input as the canvas would. */
  send(input: PortInput): void {
    this.input(input);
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
