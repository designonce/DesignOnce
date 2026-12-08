// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The browser's drawing layer for a viewer: a canvas in the element, the scene, picking data, the
// view cube and the canvas's input.

import * as THREE from 'three';
import { listenToCanvas } from '../api/canvas-input.ts';
import type { PortInput, RenderPort } from '../api/port.ts';
import type { CameraState } from '../core/camera.ts';
import { overlayLabels } from '../core/overlay-labels.ts';
import { OverlayControls } from '../ui/controls.ts';
import { Ruler } from '../ui/ruler.ts';
import { capture } from './capture.ts';
import { SceneCubeHost } from './cube-host.ts';
import { OrbitRings } from './orbit-rings.ts';
import { drawShapes, fitToPixels } from './overlay-shapes.ts';
import { faceHighlights, facesInBox, PickScene, pickAt, pickRay } from './pick.ts';
import { Scene } from './scene.ts';
import { ViewCube } from './view-cube.ts';

/** A drawing layer in an element. */
export function createRenderPort(element: HTMLElement): RenderPort {
  const holder = document.createElement('div');
  holder.style.cssText = 'position:relative;width:100%;height:100%;overflow:hidden';
  const canvas = document.createElement('canvas');
  canvas.style.cssText = 'display:block;width:100%;height:100%;touch-action:none;outline:none';
  canvas.tabIndex = 0;
  holder.append(canvas);
  element.append(holder);
  const scene = new Scene(canvas);
  const picks = new PickScene();
  // The hits a section has cut away are not hits, nor those on a model a slice-only section hides.
  const kept = <T extends { model: string; point: readonly number[] }>(hits: T[]): T[] =>
    hits.filter(
      (hit) => !scene.sections.hides(hit.model) && scene.sections.keeps(hit.model, hit.point),
    );
  const overlays = new THREE.Group();
  scene.three.add(overlays);
  const namedOverlays = new Map<string, THREE.Group>();
  scene.beforeDraw.push((camera, state, width, height) =>
    fitToPixels(overlays, { width, height }, camera, state),
  );
  const labels = overlayLabels(holder);
  const ruler = new Ruler(holder);
  const rings = new OrbitRings(() => scene.redraw());
  // The rings first, so the view cube draws over them.
  scene.overlays.unshift(() => rings.draw(scene.renderer, scene.camera, scene.size.height));
  let cube: ViewCube | undefined;
  let host: SceneCubeHost | undefined;
  const controls = new OverlayControls(
    holder,
    canvas,
    (x, y) =>
      scene.cameraState
        ? kept(pickAt(picks, scene.cameraState, x, y, port.rect())).find(
            (hit) => hit.kind === 'face' && picks.isDrawn(hit.model, hit.instance),
          )
        : undefined,
    (shapes, selected) =>
      port.setOverlay(
        'measure',
        shapes === null ? null : [...faceHighlights(picks, selected, '#d35436'), ...shapes],
      ),
    (next) => themeRequest(next),
  );
  let selectionBox: HTMLDivElement | undefined;
  let measuring = true;
  let theme: 'light' | 'dark' = 'light';
  let themeRequest: (theme: 'light' | 'dark') => void = () => {};
  let handler: (input: PortInput) => void = () => {};
  // A press on a section handle drags the handle, not the camera.
  const handleInput = new Set(['pointerdown', 'pointermove', 'pointerup', 'click']);
  const input = listenToCanvas(holder, canvas, (event) => {
    if (handleInput.has(event.type) && scene.sections.handles?.busy()) return;
    handler(event);
  });

  const port: RenderPort = {
    applyChanges(changes) {
      scene.applyChanges(changes);
      picks.updateBody(changes);
    },
    setStyles(model, body, instances) {
      scene.setInstances(
        model,
        body,
        instances.map((i) => i.matrix),
        instances.map((i) => i.bodyToPart),
      );
      picks.setInstances(
        model,
        body,
        instances.map((i) => ({ ...i, drawn: i.face.visible && (i.face.opacity ?? 1) > 0 })),
      );
      scene.styleInstances(model, body, instances);
    },
    removeBody(model, body) {
      scene.removeBody(model, body);
      picks.removeBody(model, body);
    },
    setViewerControls(options) {
      ruler.set(options.ruler, options.rulerUnit);
      scene.setGrid(options.grid, options.upAxis);
    },
    setHiddenEdges(on) {
      scene.showHiddenEdges = on;
    },
    setCamera(state: CameraState) {
      scene.setCamera(state);
      labels.setCamera(state);
      // A single mm-per-pixel ruler is not valid across different perspective depths.
      ruler.setCameraHeight(state.projection === 'perspective' ? 0 : state.height);
    },
    setBackground(color) {
      scene.background = color;
      scene.redraw();
    },
    setTheme(next) {
      theme = next;
      scene.setTheme(next);
      host?.applyTheme(next);
      cube?.setTheme(next);
      controls.setTheme(next);
    },
    onThemeRequest(handler) {
      themeRequest = handler;
      if (host) {
        host.requestTheme = handler;
      }
    },
    setOrbitRings(point) {
      if (point !== null || rings.shown) {
        rings.set(point);
        scene.redraw();
      }
    },
    setOverlay(name, shapes) {
      const old = namedOverlays.get(name);
      const group = shapes ? drawShapes(shapes, old) : undefined;
      const retained = new Set<THREE.Material>(group?.userData.materials?.values());
      const disposed = new Set<THREE.Material>();
      if (old) {
        overlays.remove(old);
        old.traverse((object) => {
          if (
            object instanceof THREE.Mesh ||
            object instanceof THREE.Line ||
            object instanceof THREE.Points
          ) {
            object.geometry.dispose();
            const materials = Array.isArray(object.material) ? object.material : [object.material];
            for (const material of materials) {
              if (!retained.has(material) && !disposed.has(material)) {
                material.dispose();
                disposed.add(material);
              }
            }
          }
        });
        namedOverlays.delete(name);
      }
      if (group) {
        namedOverlays.set(name, group);
        overlays.add(group);
      }
      labels.set(name, shapes);
      scene.redraw();
    },
    setSection(plane) {
      scene.setSections(
        plane
          ? [{ plane, models: null, cap: null, keepEdges: false, show: false, outline: null }]
          : [],
      );
    },
    setSections(list) {
      scene.setSections(list);
    },
    onContext(handler) {
      scene.onContext = handler;
    },
    onSectionMove(move) {
      if (scene.sections.handles) scene.sections.handles.onMove = move;
    },
    setMeasure(on) {
      measuring = on;
      controls.setMeasure(on);
      scene.redraw();
    },
    setInspector(inspect) {
      controls.setInspector(inspect);
    },
    setPartsList(on, parts) {
      controls.setPartsList(on, parts);
    },
    setViewCube(on, camera, actions) {
      if (on && !cube) {
        if (!host) {
          host = new SceneCubeHost(holder, scene, camera, actions);
          host.requestTheme = themeRequest;
          host.applyTheme(theme);
        }
        cube = new ViewCube(host);
        cube.mountMeasurement(controls.measure);
        controls.show(true, camera, actions);
        controls.element.style.display = 'none';
        controls.setMeasure(measuring);
      } else if (!on && cube) {
        controls.show(false);
        cube.dispose();
        controls.element.append(controls.measure);
        cube = undefined;
      }
      scene.redraw();
    },
    rect() {
      const r = canvas.getBoundingClientRect();
      return { left: r.left, top: r.top, width: r.width, height: r.height };
    },
    pickAt: (state, x, y) => kept(pickAt(picks, state, x, y, port.rect())),
    pickRay: (origin, direction) => kept(pickRay(picks, origin, direction)),
    facesInBox: (state, box) =>
      facesInBox(
        picks,
        state,
        box,
        port.rect(),
        (model, point) => !scene.sections.hides(model) && scene.sections.keeps(model, point),
      ),
    setSelectionBox(box) {
      if (!box) {
        selectionBox?.remove();
        selectionBox = undefined;
        return;
      }
      if (!selectionBox) {
        selectionBox = document.createElement('div');
        selectionBox.className = 'golf-selection-box';
        selectionBox.style.cssText =
          'position:absolute;pointer-events:none;box-sizing:border-box;' +
          'border:1px solid #2f7bd9;background:rgba(47,123,217,0.12)';
        holder.append(selectionBox);
      }
      Object.assign(selectionBox.style, {
        left: `${box.left}px`,
        top: `${box.top}px`,
        width: `${box.right - box.left}px`,
        height: `${box.bottom - box.top}px`,
      });
    },
    capture: (options) => capture(scene, options),
    three: () => ({ THREE, scene: scene.three, camera: scene.camera, renderer: scene.renderer }),
    onInput(next) {
      handler = next;
    },
    animate(step) {
      const frame = (now: number) => {
        if (step(now)) {
          requestAnimationFrame(frame);
        }
      };
      requestAnimationFrame(frame);
    },
    redraw: () => scene.redraw(),
    dispose() {
      ruler.dispose();
      cube?.dispose();
      controls.dispose();
      host?.dispose();
      input.detach();
      rings.dispose();
      labels.dispose();
      for (const name of [...namedOverlays.keys()]) port.setOverlay(name, null);
      scene.dispose();
      holder.remove();
    },
  };
  return port;
}
