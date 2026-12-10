// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The browser's drawing layer for a viewer: a canvas in the element, the scene, picking data, the
// view cube and the canvas's input.

import * as THREE from 'three';
import { listenToCanvas } from '../api/canvas-input.ts';
import type { PortInput, RenderPort } from '../api/port.ts';
import type { CameraState } from '../core/camera.ts';
import type { SchemeName } from '../core/options.ts';
import { overlayLabels } from '../core/overlay-labels.ts';
import { OverlayControls } from '../ui/controls.ts';
import { ControlsHint } from '../ui/controls-hint.ts';
import { GroupDots } from '../ui/group-dots.ts';
import { ReferenceBadges } from '../ui/reference-badges.ts';
import { Ruler } from '../ui/ruler.ts';
import { capture } from './capture.ts';
import { SceneCubeHost } from './cube-host.ts';
import { FaceIdPass } from './face-ids.ts';
import { OrbitRings } from './orbit-rings.ts';
import { drawShapes, fitToPixels } from './overlay-shapes.ts';
import {
  faceEdgeLines,
  faceHighlights,
  facesInBox,
  facesTouchingBox,
  PickScene,
  pickAt,
  pickRay,
  pickSurface,
  snapAt,
} from './pick.ts';
import { pickReference, type ReferenceGizmo, ReferenceGizmos } from './reference-gizmos.ts';
import { Scene } from './scene.ts';
import { ViewCube } from './view-cube.ts';

/** Keep camera motion and clicks from gizmos and section handles, but end a recorded press. */
export function forwardsCanvasInput(
  type: PortInput['type'],
  sectionBusy: boolean,
  referenceBusy: boolean,
): boolean {
  if (type === 'pointerup' || type === 'pointercancel') return true;
  return !(
    ['pointerdown', 'pointermove', 'click'].includes(type) &&
    (sectionBusy || referenceBusy)
  );
}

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
  const faceIds = new FaceIdPass(scene.renderer);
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
  const references = new ReferenceGizmos(
    () => scene.camera,
    canvas,
    () => scene.redraw(),
  );
  let referenceCandidates: readonly ReferenceGizmo[] = [];
  scene.overlays.push(() => references.draw(scene.renderer));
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
  /** What the box preview draws: its body version, colour and faces; null when it draws nothing. */
  let boxPreviewKey: string | null = null;
  let dots: GroupDots | undefined;
  let badges: ReferenceBadges | undefined;
  let tool: import('../api/reference-tool.ts').ReferenceTool | undefined;
  let referenceBusyChange: () => void = () => {};
  references.onBusyChange = () => {
    if (tool?.on) tool.refreshPreview();
    referenceBusyChange();
  };
  const hint = new ControlsHint(holder);
  let scheme: SchemeName = 'select';
  let stopDotReferences: (() => void) | undefined;
  controls.reference.addEventListener('click', () => {
    if (tool && !tool.on) controls.setActive(false);
    if (tool) tool.on = !tool.on;
    controls.reference.setAttribute('aria-pressed', String(tool?.on ?? false));
    hint.update(scheme, tool?.on ?? false, selectOnClick, controls.measuring);
    scene.redraw();
  });
  let selectOnClick = true;
  let measureActiveHandler: (on: boolean) => void = () => {};
  controls.onActiveChange = (on) => {
    if (on && tool?.on) tool.on = false;
    badges?.element.toggleAttribute('hidden', on);
    controls.reference.setAttribute('aria-pressed', String(tool?.on ?? false));
    hint.update(scheme, tool?.on ?? false, selectOnClick, on);
    measureActiveHandler(on);
    scene.redraw();
  };
  hint.update(scheme, false);
  let measuring = true;
  let theme: 'light' | 'dark' = 'light';
  let themeRequest: (theme: 'light' | 'dark') => void = () => {};
  let handler: (input: PortInput) => void = () => {};
  // A press on a section handle or reference gizmo drags it, not the camera.
  const input = listenToCanvas(holder, canvas, (event) => {
    if (event.type === 'pointermove' || event.type === 'pointerleave') references.onBusyChange();
    if (!forwardsCanvasInput(event.type, !!scene.sections.handles?.busy(), references.busy()))
      return;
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
      scene.styleInstances(model, body, instances);
    },
    removeBody(model, body) {
      scene.removeBody(model, body);
      picks.removeBody(model, body);
    },
    setViewerControls(options) {
      ruler.set(options.ruler, options.rulerUnit);
      scene.setGrid(options.grid, options.upAxis);
      scheme = options.scheme ?? 'select';
      selectOnClick = options.selectOnClick;
      hint.update(scheme, tool?.on ?? false, selectOnClick, controls.measuring);
    },
    setReferenceUi(state) {
      stopDotReferences?.();
      dots?.dispose();
      badges?.dispose();
      tool = state.tool;
      dots = new GroupDots(
        holder,
        state.group,
        state.choose,
        () => state.hasSelection() || state.references.list().length > 0,
      );
      badges = new ReferenceBadges(holder, state.references);
      badges.element.toggleAttribute('hidden', controls.measuring);
      stopDotReferences = state.references.onChange(() => dots?.update());
      port.refreshReferenceUi?.();
    },
    refreshReferenceUi() {
      dots?.update();
      controls.reference.setAttribute('aria-pressed', String(tool?.on ?? false));
      hint.update(scheme, tool?.on ?? false, selectOnClick, controls.measuring);
    },
    addHint(options) {
      return hint.add(options);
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
        group.name = name;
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
    referenceGizmoBusy: () => references.busy(),
    onReferenceGizmoBusyChange(callback) {
      referenceBusyChange = callback;
    },
    setReferenceGizmos(gizmos) {
      references.set(gizmos);
    },
    setReferenceCandidates(gizmos) {
      referenceCandidates = gizmos;
    },
    onReferenceMove(handler) {
      references.onMove = handler;
    },
    onReferencePreview(handler, clear) {
      references.onPreview = handler;
      references.onClearPreview = clear;
    },
    pickReference(state, x, y) {
      return pickReference(referenceCandidates, state, x, y, port.rect());
    },
    setMeasure(on) {
      measuring = on;
      controls.setMeasure(on);
      scene.redraw();
    },
    setMeasureActive(on) {
      controls.setActive(on);
    },
    onMeasureActive(handler) {
      measureActiveHandler = handler;
    },
    isMeasureActive() {
      return controls.measuring;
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
        cube.mountReferences(controls.reference);
        controls.show(true, camera, actions);
        controls.element.style.display = 'none';
        controls.setMeasure(measuring);
      } else if (!on && cube) {
        controls.show(false);
        cube.dispose();
        controls.element.append(controls.measure, controls.reference);
        controls.element.style.display = '';
        cube = undefined;
      }
      scene.redraw();
    },
    rect() {
      const r = canvas.getBoundingClientRect();
      return { left: r.left, top: r.top, width: r.width, height: r.height };
    },
    pickAt: (state, x, y) => kept(pickAt(picks, state, x, y, port.rect())),
    pickSurface: (state, x, y) => {
      return pickSurface(
        picks,
        state,
        x,
        y,
        port.rect(),
        (model, point) => !scene.sections.hides(model) && scene.sections.keeps(model, point),
      );
    },
    snapAt: (state, x, y, radius) =>
      snapAt(
        picks,
        state,
        x,
        y,
        radius,
        port.rect(),
        (model, point) => !scene.sections.hides(model) && scene.sections.keeps(model, point),
      ),
    pickRay: (origin, direction) => kept(pickRay(picks, origin, direction)),
    facesInBox: (state, box) =>
      facesInBox(
        picks,
        state,
        box,
        port.rect(),
        (model, point) => !scene.sections.hides(model) && scene.sections.keeps(model, point),
      ),
    facesTouchingBox: (state, box) =>
      facesTouchingBox(
        picks,
        state,
        box,
        port.rect(),
        (model, point) => !scene.sections.hides(model) && scene.sections.keeps(model, point),
      ),
    visibleFaces(_state, box, faces) {
      if (!faces.length) return [];
      scene.fitDepth(scene.camera, _state);
      const draws = scene.idDraws();
      const ids = faceIds.read(
        draws,
        scene.camera,
        box,
        port.rect(),
        scene.renderer.getPixelRatio(),
        scene.sections.idOccluders(),
      );
      const visible = new Set<string>();
      for (const id of ids) {
        // The draws' ids are in ascending runs: find the last draw starting below the id.
        let low = 0,
          high = draws.length - 1;
        while (low < high) {
          const mid = (low + high + 1) >> 1;
          if (draws[mid].base < id) low = mid;
          else high = mid - 1;
        }
        const draw = draws[low];
        if (!draw || id <= draw.base || id > draw.base + draw.faceCount * draw.matrices.length)
          continue;
        const index = id - draw.base - 1;
        const instance = Math.floor(index / draw.faceCount);
        const face = draw.faceIds[index % draw.faceCount];
        const path = picks.bodies.get(`${draw.model}\u0000${draw.body}`)?.instances[instance]?.path;
        if (face && path) visible.add(`${draw.model}\u0000${path}\u0000${face}`);
      }
      return faces.filter((f) => visible.has(`${f.model}\u0000${f.instance}\u0000${f.id}`));
    },
    setHover(face, color) {
      port.setOverlay(
        'hover',
        face
          ? [
              ...faceHighlights(picks, [face], color).map((shape) => ({
                ...shape,
                style: { ...shape.style, opacity: 0.5, depth: 'offset' as const },
              })),
              ...faceEdgeLines(
                picks,
                [{ model: face.model, instance: face.path, id: face.faceId }],
                color,
              ).map((shape) => ({ ...shape, style: { ...shape.style, onTop: true } })),
            ]
          : null,
      );
    },
    setBoxPreview(faces, color) {
      // A move that changes neither the faces, their colour nor the bodies draws the same lines.
      const key = faces?.length
        ? [
            picks.version,
            color,
            ...faces.map((f) => `${f.model}\u0000${f.instance}\u0000${f.id}`),
          ].join('\u0001')
        : null;
      if (key === boxPreviewKey) return;
      boxPreviewKey = key;
      if (!faces?.length) {
        port.setOverlay('box-preview', null);
        return;
      }
      const shapes = faceEdgeLines(picks, faces, color);
      port.setOverlay('box-preview', shapes.length ? shapes : null);
    },
    setSelectionBox(box) {
      hint.setBoxDrag(box !== null);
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
      stopDotReferences?.();
      dots?.dispose();
      badges?.dispose();
      hint.dispose();
      ruler.dispose();
      cube?.dispose();
      controls.dispose();
      host?.dispose();
      input.detach();
      rings.dispose();
      references.dispose();
      labels.dispose();
      for (const name of [...namedOverlays.keys()]) port.setOverlay(name, null);
      faceIds.dispose();
      scene.dispose();
      holder.remove();
    },
  };
  return port;
}
