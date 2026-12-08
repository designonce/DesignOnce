// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The Three.js view cube's host: its camera, renderer and navigation actions.

import { Vector3 } from 'three';
import type { CubeActions } from '../api/port.ts';
import { type Camera, cameraState } from '../core/camera.ts';
import type { HomeStep } from '../core/home.ts';
import { applyUiTheme, installUiStyles } from '../ui/theme.ts';
import type { Scene } from './scene.ts';
import type { CubeHost, ViewerTheme } from './view-cube.ts';

export class SceneCubeHost extends EventTarget implements CubeHost {
  readonly element: HTMLElement;
  readonly overlay: HTMLElement;
  theme: ViewerTheme = 'light';
  disposed = false;
  private readonly view: Scene;
  private readonly live: Camera;
  /** Asks the viewer for another theme; the viewer then calls `applyTheme`. */
  requestTheme: (theme: ViewerTheme) => void = (theme) => this.applyTheme(theme);
  private readonly actions: CubeActions;

  constructor(element: HTMLElement, scene: Scene, camera: Camera, actions: CubeActions) {
    super();
    this.actions = actions;
    this.element = element;
    this.overlay = element;
    this.view = scene;
    this.live = camera;
    element.classList.add('golf-viewer-ui');
    installUiStyles(element);
    applyUiTheme(element, this.theme, false);
    scene.overlays.push(() => this.dispatchEvent(new Event('render')));
  }

  /** Sets the controls' colours for a theme. */
  applyTheme(theme: ViewerTheme): void {
    this.theme = theme;
    applyUiTheme(this.element, theme, false);
    this.dispatchEvent(new Event('themechange'));
    this.invalidate();
  }

  setTheme(theme: ViewerTheme): void {
    this.requestTheme(theme);
  }

  get camera() {
    return this.view.camera;
  }

  get target(): Vector3 {
    return new Vector3(...cameraState(this.live).target);
  }

  get scene() {
    return this.view;
  }

  get renderer() {
    return this.view.renderer;
  }

  get canvas() {
    return this.view.renderer.domElement;
  }

  flyTo(position: Vector3, target: Vector3, _duration: number, up: Vector3): void {
    const direction = target.clone().sub(position).normalize();
    this.actions.move(
      {
        ...cameraState(this.live),
        direction: direction.toArray() as [number, number, number],
        up: up.toArray() as [number, number, number],
        target: target.toArray() as [number, number, number],
      },
      'view',
    );
  }

  /** The home button: the viewer's next home step (`viewer.home()`). */
  home(): void {
    this.actions.home();
  }

  homeLabel(): string {
    return HOME_LABELS[this.actions.homeStep()];
  }

  roll(angle: number): void {
    const state = cameraState(this.live);
    const direction = new Vector3(...state.direction).normalize();
    const up = new Vector3(...state.up).applyAxisAngle(direction, angle);
    this.actions.move({ ...state, up: up.toArray() as [number, number, number] }, 'roll');
  }

  invalidate(): void {
    this.view.redraw();
  }

  dispose(): void {
    this.disposed = true;
    this.dispatchEvent(new Event('dispose'));
  }
}

/** The home button's tooltip for each step. */
const HOME_LABELS: Record<HomeStep, string> = {
  orientation: 'Reset Orientation',
  position: 'Reset Position',
  zoom: 'Reset Zoom',
};
