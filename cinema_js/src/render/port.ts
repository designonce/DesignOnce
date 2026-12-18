// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The browser's drawing layer for a viewer: a canvas in the element, the scene, picking data, the
// view cube and the canvas's input.

import * as THREE from 'three';
import { listenToCanvas } from '../api/canvas-input.ts';
import { type DisplayRow, displayStyles, edgeDisplayStyles } from '../api/display-layer.ts';
import type {
  CurveStyle,
  InputHandler,
  InstanceStyle,
  RenderPort,
  ScanLabel,
} from '../api/port.ts';
import type { CameraState } from '../core/camera.ts';
import { look } from '../core/look.ts';
import { overlayLabels } from '../core/overlay-labels.ts';
import type { Shape } from '../core/shapes.ts';
import { Vec3 } from '../core/vec3.ts';
import { AssemblyTreePanel } from '../ui/assembly-tree.ts';
import { OverlayControls } from '../ui/controls.ts';
import { ControlsHint } from '../ui/controls-hint.ts';
import { GroupDots } from '../ui/group-dots.ts';
import { ReferenceBadges } from '../ui/reference-badges.ts';
import { Ruler } from '../ui/ruler.ts';
import { capture, captureFrame, drawnCamera } from './capture.ts';
import { SceneCubeHost } from './cube-host.ts';
import { EDGE_COLOR } from './edges.ts';
import { FaceIdPass } from './face-ids.ts';
import { OrbitRings } from './orbit-rings.ts';
import { drawShapes, fitToPixels } from './overlay-shapes.ts';
import {
  type BoxFace,
  faceEdgeLines,
  faceHighlights,
  facesInBox,
  facesTouchingBox,
  type Hit,
  PickScene,
  pickAt,
  pickRay,
  pickSurface,
  previewPath,
  snapAt,
} from './pick.ts';
import { pickReference, type ReferenceGizmo, ReferenceGizmos } from './reference-gizmos.ts';
import { type GridTint, Scene } from './scene.ts';
import { sectionClip } from './section-clip.ts';
import { TransformInput } from './transform-input.ts';
import { ViewCube } from './view-cube.ts';

/** Faces as `faceEdgeLines` takes them. */
function boxFaces(faces: readonly { model: string; path: string; faceId: string }[]): BoxFace[] {
  return faces.map((f) => ({ model: f.model, instance: f.path, id: f.faceId }));
}

/** A drawing layer in an element. */
export function createRenderPort(
  element: HTMLElement,
  options: { alpha?: boolean } = {},
): RenderPort {
  const holder = document.createElement('div');
  holder.style.cssText =
    'position:relative;width:100%;height:100%;overflow:hidden;container-type:inline-size';
  const canvas = document.createElement('canvas');
  canvas.style.cssText = 'display:block;width:100%;height:100%;outline:none';
  canvas.tabIndex = 0;
  holder.append(canvas);
  element.append(holder);
  const scene = new Scene(canvas, undefined, undefined, options.alpha ?? false);
  /** The line of a running scan (`viewer.scan`), over the canvas. */
  let scanLine: HTMLDivElement | undefined;
  let scanLabel: HTMLDivElement | undefined;
  /** The page's status (`viewer.showStatus`): hidden while a scan's label shows. */
  let statusLabel: HTMLDivElement | undefined;
  const topLabel = (className: string, label: ScanLabel) => {
    const element = document.createElement('div');
    element.className = className;
    element.textContent = label.text;
    element.style.cssText =
      'position:absolute;top:12px;left:50%;transform:translateX(-50%);pointer-events:none;' +
      'z-index:2;white-space:nowrap;letter-spacing:0.02em;' +
      'font:600 13px/1.3 var(--golf-font-display, system-ui, sans-serif)';
    element.style.color = label.color;
    element.style.textShadow = `0 0 2px ${label.halo}, 0 0 4px ${label.halo}`;
    holder.append(element);
    return element;
  };
  const syncStatus = () => {
    if (statusLabel) statusLabel.hidden = scanLabel !== undefined;
  };
  const picks = new PickScene();
  let epoch = 0;
  const faceIds = new FaceIdPass(scene.renderer, () => scene.gpu.limits);
  scene.beforeDraw.push(() => {
    if (scene.isAnimating) faceIds.invalidate();
  });
  // The hits a section has cut away are not hits, nor those on a model a slice-only section hides.
  const kept = <T extends { model: string; point: readonly number[] }>(hits: T[]): T[] =>
    hits.filter(
      (hit) => !scene.sections.hides(hit.model) && scene.sections.keeps(hit.model, hit.point),
    );
  // The section cap nearest under the pointer: where a capped section bounds what is kept just in
  // front of the first face hit, and the body of that face crosses the ray behind the plane as the
  // cap's stencil counts it, back faces up and front faces down, to other than zero. Hits from its
  // depth on are hidden.
  const capUnder = (state: CameraState, hits: readonly Hit[], source = picks) => {
    let nearest: {
      model: string;
      path: string;
      body: string;
      instance: number;
      section: number;
      depth: number;
      point: number[];
      normal: number[];
    } | null = null;
    for (const face of hits) {
      if (face.kind !== 'face') continue;
      const located = source.locate(face.model, face.instance);
      if (!located) continue;
      const toward =
        state.projection === 'perspective'
          ? face.point.map((v, i) => scene.camera.position.getComponent(i) - v)
          : [...state.direction].map((v) => -v);
      const length = Math.hypot(...toward);
      if (!length) continue;
      const direction = toward.map((v) => v / length);
      const found = scene.sections.capAt(face.model, face.point, direction);
      if (!found || !scene.bodyCapVisible(face.model, located.body, located.instance, found.index))
        continue;
      const depth = face.depth - found.distance;
      if (nearest && depth >= nearest.depth) continue;
      let count = 0;
      for (const hit of hits) {
        if (
          hit.kind === 'face' &&
          hit.depth > depth &&
          hit.model === face.model &&
          hit.instance === face.instance
        )
          count += hit.inside ? 1 : -1;
      }
      if (count === 0) continue;
      nearest = {
        model: face.model,
        path: face.instance,
        ...located,
        section: found.index,
        depth,
        point: face.point.map((v, i) => v + direction[i] * found.distance),
        normal: scene.sections.sections[found.index].plane.slice(0, 3),
      };
    }
    return nearest && !hits.some((hit) => hit.kind === 'face' && hit.depth < nearest.depth)
      ? nearest
      : null;
  };
  const outside = (hit: Hit): Hit => {
    const copy = { ...hit };
    delete copy.inside;
    return copy;
  };
  const overlays = new THREE.Group();
  scene.three.add(overlays);
  const namedOverlays = new Map<string, THREE.Group>();
  // Overlays drawn on a model's faces, by name, with that model: the sections that cut the model
  // cut them too.
  const faceOverlays = new Map<string, string>();
  scene.beforeDraw.push(() => {
    for (const [name, model] of faceOverlays) {
      const clip = scene.sections.bodyClip(model);
      namedOverlays.get(name)?.traverse((object) => {
        if (!(object instanceof THREE.Mesh || object instanceof THREE.Points)) return;
        for (const material of [object.material].flat()) sectionClip(material, clip);
      });
    }
  });
  /** Draws `faces` of each model as its own overlay, named from `prefix`, cut as the model is. */
  function setFaceOverlays<F extends { model: string }>(
    prefix: string,
    faces: readonly F[],
    shapes: (faces: F[]) => Shape[],
  ): void {
    const byModel = new Map<string, F[]>();
    for (const face of faces) byModel.set(face.model, [...(byModel.get(face.model) ?? []), face]);
    for (const name of [...faceOverlays.keys()]) {
      const model = faceOverlays.get(name);
      if (!name.startsWith(prefix) || (model !== undefined && byModel.has(model))) continue;
      faceOverlays.delete(name);
      port.setOverlay(name, null);
    }
    for (const [model, own] of byModel) {
      const name = `${prefix}${model}`;
      const drawn = shapes(own);
      port.setOverlay(name, drawn.length ? drawn : null);
      if (drawn.length) faceOverlays.set(name, model);
      else faceOverlays.delete(name);
    }
  }
  /**
   * Draws each of `faces` as an overlay of its own, named from `prefix` and `key(face)`, cut as its
   * model is. A face whose key is unchanged keeps the overlay it has, so drawing the same faces
   * again costs only their keys.
   */
  function setKeyedFaceOverlays<F extends { model: string }>(
    prefix: string,
    faces: readonly F[],
    key: (face: F) => string,
    shapes: (face: F) => Shape[],
  ): void {
    const wanted = new Map(faces.map((face) => [`${prefix}${key(face)}`, face]));
    for (const name of [...faceOverlays.keys()]) {
      if (!name.startsWith(prefix) || wanted.has(name)) continue;
      faceOverlays.delete(name);
      port.setOverlay(name, null);
    }
    for (const [name, face] of wanted) {
      if (faceOverlays.has(name)) continue;
      const drawn = shapes(face);
      if (!drawn.length) continue;
      port.setOverlay(name, drawn);
      faceOverlays.set(name, face.model);
    }
  }
  // Numbers for the face and edge meshes of the pick scene, which a geometry change replaces.
  const meshNumbers = new WeakMap<object, number>();
  let meshCount = 0;
  const meshNumber = (mesh: object | undefined) => {
    if (!mesh) return -1;
    let n = meshNumbers.get(mesh);
    if (n === undefined) {
      n = meshCount++;
      meshNumbers.set(mesh, n);
    }
    return n;
  };
  /** What a selected face's overlay is drawn from: it is drawn again when this changes. */
  const selectedFaceKey = (f: { model: string; path: string; faceId: string; color: string }) => {
    const at = picks.instance(f.model, f.path);
    const mesh = at?.body.faces.get(f.faceId);
    return JSON.stringify([
      f.model,
      f.path,
      f.faceId,
      f.color,
      scene.highlightFill,
      at?.matrix ?? null,
      meshNumber(mesh),
      (mesh?.edges ?? []).map((id) => meshNumber(at?.body.edges.get(id))),
    ]);
  };
  scene.beforeDraw.push((camera, state, width, height) =>
    fitToPixels(overlays, { width, height }, camera, state),
  );
  const labels = overlayLabels(holder);
  const ruler = new Ruler(holder);
  const rings = new OrbitRings(() => scene.redraw());
  const transforms = new TransformInput();
  scene.sections.handles?.setInput(transforms);
  const references = new ReferenceGizmos(
    () => scene.camera,
    canvas,
    () => scene.redraw(),
  );
  transforms.add(
    { id: 'reference-gizmo', kind: 'reference-gizmo', index: 0 },
    references.handleControl(),
  );
  let referenceCandidates: readonly ReferenceGizmo[] = [];
  let activeGizmo: Pick<ReferenceGizmo, 'name' | 'kind'> | undefined;
  let handleCancelled: () => void = () => {};
  scene.overlays.push(() => references.draw(scene.renderer));
  // The rings first, so the view cube draws over them.
  scene.overlays.unshift(() => rings.draw(scene.renderer, scene.camera, scene.size.height));
  let cube: ViewCube | undefined;
  let host: SceneCubeHost | undefined;
  const controls = new OverlayControls(
    holder,
    canvas,
    (shapes) => port.setOverlay('measure', shapes),
    (next) => themeRequest(next),
  );
  /** The instances' body names and numbers for the scene's grid tints. */
  function gridTints(
    faces: readonly { model: string; path: string; faceId: string }[],
    color: string,
  ): GridTint[] {
    return faces.flatMap((f) => {
      const at = picks.locate(f.model, f.path);
      return at ? [{ model: f.model, ...at, face: f.faceId, color }] : [];
    });
  }
  // The selected faces and section caps, drawn as the hover is: in the surface grid look, the faces'
  // lines take their colour, over a fill, with their edges over everything.
  let selectionLook: {
    faces: readonly { model: string; path: string; faceId: string; color: string }[];
    caps: readonly { model: string; path: string; section: number; color: string }[];
  } = { faces: [], caps: [] };
  function drawSelectionLook(): void {
    // A hidden instance's selection is kept, but not drawn.
    const faces = selectionLook.faces.filter((f) => picks.isShown(f.model, f.path));
    const caps = selectionLook.caps.filter((c) => picks.isShown(c.model, c.path));
    scene.setHighlightCaps(
      'selection',
      caps.flatMap((c) => {
        const at = picks.locate(c.model, c.path);
        return at ? [{ model: c.model, ...at, section: c.section, color: c.color }] : [];
      }),
    );
    scene.setHighlightCuts(
      'selection',
      faces.flatMap((f) => {
        const at = picks.locate(f.model, f.path);
        return at ? [{ model: f.model, ...at, face: f.faceId, color: f.color }] : [];
      }),
    );
    const grid = scene.gridOn;
    scene.setGridTints('selection', grid ? faces.flatMap((f) => gridTints([f], f.color)) : null);
    // Each face its own overlay, so selecting one more face, or drawing the same selection again
    // (once for each restyled body, and on each section move), builds no other face's shapes.
    setKeyedFaceOverlays('selection\u0000', grid ? faces : [], selectedFaceKey, (f) => [
      ...(scene.highlightFill
        ? faceHighlights(picks, [f], f.color).map((shape) => ({
            ...shape,
            style: { ...shape.style, opacity: 0.5, depth: 'offset' as const },
          }))
        : []),
      ...faceEdgeLines(picks, boxFaces([f]), f.color).map((shape) => ({
        ...shape,
        style: { ...shape.style, onTop: true },
      })),
    ]);
  }
  let assembly: AssemblyTreePanel | undefined;
  let selectionBox: HTMLDivElement | undefined;
  /** What the box preview draws: its body version, colour and faces; null when it draws nothing. */
  let boxPreviewKey: string | null = null;
  let dots: GroupDots | undefined;
  let groupDotsVisible = true;
  let badges: ReferenceBadges | undefined;
  let tool: import('../api/reference-tool.ts').ReferenceTool | undefined;
  let referenceBusyChange: () => void = () => {};
  references.onBusyChange = () => {
    if (tool?.on) tool.refreshPreview();
    referenceBusyChange();
  };
  const hint = new ControlsHint(holder);
  let effectiveBindings: readonly import('../core/binding-types.ts').InputBinding[] | null = null;
  let controlsEnabled = true;
  let sectionHandle = false;
  let referenceHandle = false;
  const updateTouchAction = () => {
    canvas.style.touchAction =
      controlsEnabled ||
      selectOnClick ||
      controls.measuring ||
      tool?.on ||
      sectionHandle ||
      referenceHandle
        ? 'none'
        : 'auto';
  };
  let stopDotReferences: (() => void) | undefined;
  let toolRequest: (tool: 'measure' | 'reference', on: boolean) => void = () => {};
  controls.reference.addEventListener('click', () =>
    toolRequest('reference', !(tool?.on ?? false)),
  );
  controls.onMeasureRequest = (on) => toolRequest('measure', on);
  controls.onClearSelection = () => clearSelection();
  controls.onReferenceChoice = (kind) => {
    if (tool) tool.kind = kind;
  };
  scene.beforeDraw.push(() => controls.layoutReferenceRing());
  let selectOnClick = true;
  let clearSelection: () => void = () => {};
  let measureActiveHandler: (on: boolean) => void = () => {};
  controls.onActiveChange = (on) => {
    badges?.element.toggleAttribute('hidden', on);
    controls.reference.setAttribute('aria-pressed', String(tool?.on ?? false));
    hint.update(
      tool?.on ?? false,
      selectOnClick,
      on,
      controlsEnabled,
      undefined,
      effectiveBindings,
    );
    updateTouchAction();
    measureActiveHandler(on);
    scene.redraw();
  };
  hint.update(false, selectOnClick, false, controlsEnabled, undefined, effectiveBindings);
  let measuring = true;
  let theme: 'light' | 'dark' = 'light';
  let themeRequest: (theme: 'light' | 'dark') => void = () => {};
  let handler: InputHandler = () => ({ consumed: false });
  const input = listenToCanvas(holder, canvas, (event) => {
    if (event.type === 'pointerleave') {
      references.clearHover();
      scene.sections.handles?.clearHover();
    }
    return handler(event);
  });

  const temporaryEdges = (
    name: string,
    faces: readonly { model: string; instance: string; id: string }[],
    styles: readonly CurveStyle[],
  ) => {
    const rows: Array<{
      model: string;
      body: string;
      instance: number;
      group: { ids: string[]; color: string; width: number; shape: 'tube'; radius: number };
    }> = [];
    faces.forEach((face, index) => {
      const style = styles[index];
      if (style?.shape !== 'tube' || !style.radius) return;
      for (const [key, body] of picks.bodies) {
        if (body.model !== face.model) continue;
        const instance = body.instances.findIndex((i) => i.path === face.instance);
        if (instance < 0) continue;
        const ids = body.faces.get(face.id)?.edges?.filter((id) => body.edges.has(id)) ?? [];
        if (ids.length)
          rows.push({
            model: face.model,
            body: key.slice(key.indexOf('\u0000') + 1),
            instance,
            group: {
              ids,
              color: style.color,
              width: style.width,
              shape: 'tube',
              radius: style.radius,
            },
          });
      }
    });
    scene.setTemporaryEdges(name, rows);
  };

  const temporaryContours = (
    name: string,
    faces: readonly { model: string; instance: string; id: string }[],
    color: string,
  ) => {
    const rows: Array<{
      model: string;
      body: string;
      instance: number;
      face: string;
      style: CurveStyle;
    }> = [];
    faces.forEach((face) => {
      for (const [key, body] of picks.bodies) {
        if (body.model !== face.model || !body.faces.has(face.id)) continue;
        const instance = body.instances.findIndex((item) => item.path === face.instance);
        if (instance < 0) continue;
        rows.push({
          model: face.model,
          body: key.slice(key.indexOf('\u0000') + 1),
          instance,
          face: face.id,
          style: { color, width: look.highlightWidth, shape: 'line' },
        });
      }
    });
    scene.setTemporaryContours(name, rows);
  };

  const layers = new Map<string, { rows: readonly DisplayRow[]; capture: boolean }>();
  let capturing = false;
  const authored = new Map<string, { model: string; body: string; rows: InstanceStyle[] }>();
  let edgeDisplay: 'visible' | 'hidden' | 'wireframe' = 'visible';
  let edgeDisplayRequest: (mode: 'visible' | 'hidden' | 'wireframe') => void = () => {};
  const applyStyles = (model: string, body: string, instances: InstanceStyle[]) => {
    const rows = edgeDisplayStyles(
      displayStyles(
        model,
        instances,
        [...layers.values()]
          .filter((layer) => !capturing || layer.capture)
          .map((layer) => layer.rows),
      ),
      edgeDisplay,
      theme === 'dark' ? '#d5dce5' : EDGE_COLOR,
    );
    faceIds.invalidate();
    scene.setInstances(
      model,
      body,
      rows.map((i) => i.matrix),
      rows.map((i) => i.bodyToPart),
    );
    picks.setInstances(
      model,
      body,
      rows.map((i) => ({
        ...i,
        drawn:
          i.face.visible &&
          (i.face.surface === 'wireframe'
            ? i.edge.visible && (i.edge.opacity ?? 1) > 0
            : (i.face.opacity ?? 1) > 0),
        shown: i.face.visible,
        excludedFaces:
          i.face.surface === 'wireframe'
            ? [...(picks.bodies.get(`${model}\u0000${body}`)?.faces.keys() ?? [])]
            : i.faces
                .filter(
                  ({ style }) =>
                    style.visible === false || style.opacity === 0 || style.surface === 'wireframe',
                )
                .map(({ id }) => id),
      })),
    );
    scene.styleInstances(model, body, rows);
    // Hiding or showing an instance hides or shows its selection.
    if (
      selectionLook.faces.some((f) => f.model === model) ||
      selectionLook.caps.some((c) => c.model === model)
    )
      drawSelectionLook();
  };

  scene.setCaptureLayerMode((on) => {
    capturing = on;
    const exploration = namedOverlays.get('golf-exploration');
    if (exploration) exploration.visible = !on;
    for (const { model, body, rows } of authored.values()) applyStyles(model, body, rows);
  });

  const port: RenderPort = {
    applyChanges(changes) {
      epoch++;
      faceIds.invalidate();
      scene.applyChanges(changes);
      picks.updateBody(changes);
    },
    setStyles(model, body, instances) {
      epoch++;
      authored.set(JSON.stringify([model, body]), {
        model,
        body,
        rows: instances.map((row) => ({ ...row, duration: 0 })),
      });
      applyStyles(model, body, instances);
    },
    setDisplayLayer(name, rows, capture) {
      epoch++;
      if (rows)
        layers.set(name, {
          rows: rows.map((row) => ({ ...row, style: { ...row.style } })),
          capture,
        });
      else layers.delete(name);
      for (const { model, body, rows: instances } of authored.values())
        applyStyles(model, body, instances);
    },
    dropDisplayLayerRows(model) {
      for (const [name, layer] of layers)
        layers.set(name, { ...layer, rows: layer.rows.filter((row) => row.model !== model) });
    },
    removeBody(model, body) {
      epoch++;
      authored.delete(JSON.stringify([model, body]));
      faceIds.invalidate();
      scene.removeBody(model, body);
      picks.removeBody(model, body);
    },
    setViewerControls(options) {
      groupDotsVisible = options.groupDots;
      dots?.setVisible(groupDotsVisible);
      holder.classList.toggle('golf-no-cursor', !options.cursor);
      ruler.set(options.ruler, options.rulerUnit);
      scene.setGrid(options.grid, options.upAxis);
      effectiveBindings = options.bindings ?? null;
      selectOnClick = options.selectOnClick;
      controlsEnabled = options.controls;
      updateTouchAction();
      hint.update(
        tool?.on ?? false,
        selectOnClick,
        controls.measuring,
        controlsEnabled,
        undefined,
        effectiveBindings,
      );
    },
    setReferenceUi(state) {
      stopDotReferences?.();
      dots?.dispose();
      badges?.dispose();
      tool = state.tool;
      updateTouchAction();
      const store = state.references;
      dots = new GroupDots(
        holder,
        state.group,
        state.choose,
        () => state.hasSelection() || store.list().length > 0,
      );
      dots.setVisible(groupDotsVisible);
      badges = new ReferenceBadges(holder, store);
      badges.element.toggleAttribute('hidden', controls.measuring);
      stopDotReferences = store.onChange(() => dots?.update());
      port.refreshReferenceUi?.();
    },
    refreshReferenceUi() {
      dots?.update();
      updateTouchAction();
      controls.reference.setAttribute('aria-pressed', String(tool?.on ?? false));
      controls.setReferenceChoices(tool?.on ?? false, tool?.kind ?? 'point');
      hint.update(
        tool?.on ?? false,
        selectOnClick,
        controls.measuring,
        controlsEnabled,
        undefined,
        effectiveBindings,
      );
    },
    addHint(options) {
      return hint.add(options);
    },
    setHiddenEdges(on) {
      port.setEdgeDisplay?.(on ? 'hidden' : 'visible');
    },
    setEdgeDisplay(mode) {
      epoch++;
      edgeDisplay = mode;
      if (host) host.edgeDisplay = mode;
      scene.showHiddenEdges = mode === 'hidden';
      scene.sections.setWireframe(
        mode === 'wireframe' ? (theme === 'dark' ? '#d5dce5' : EDGE_COLOR) : null,
      );
      for (const { model, body, rows } of authored.values()) applyStyles(model, body, rows);
      scene.redraw();
    },
    onEdgeDisplayRequest(handler) {
      edgeDisplayRequest = handler;
      if (host) host.requestEdgeDisplay = handler;
    },
    setCamera(state: CameraState) {
      epoch++;
      faceIds.invalidate();
      scene.setCamera(state);
      labels.setCamera(state);
      // A single mm-per-pixel ruler is not valid across different perspective depths.
      ruler.setCameraHeight(state.projection === 'perspective' ? 0 : state.height);
    },
    setBackground(color, transparent = false) {
      scene.setBackground(color, transparent);
    },
    setSurfaceGrid(look) {
      scene.setSurfaceGrid(look);
      drawSelectionLook();
    },
    setSectionHandleHover(color) {
      scene.setSectionHandleHover(color);
    },
    setTheme(next) {
      theme = next;
      scene.setTheme(next);
      if (edgeDisplay === 'wireframe')
        scene.sections.setWireframe(next === 'dark' ? '#d5dce5' : EDGE_COLOR);
      if (edgeDisplay === 'wireframe')
        for (const { model, body, rows } of authored.values()) applyStyles(model, body, rows);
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
    setExploration(event, selected) {
      const shapes: Shape[] = [];
      const style = { color: '#0085cc', width: 2, depth: 'model' as const };
      const line = (points: [number, number, number][]) =>
        shapes.push({ type: 'line', points, style });
      for (const { camera, rect, query, radius, centre: pixel } of event) {
        const [left, top, w, h] = rect;
        const inverse = new THREE.Matrix4()
          .fromArray(camera.view)
          .invert()
          .multiply(new THREE.Matrix4().fromArray(camera.projectionMatrix).invert());
        const world = (x: number, y: number, z: number) =>
          new THREE.Vector3((2 * (x - left)) / w - 1, 1 - (2 * (y - top)) / h, z)
            .applyMatrix4(inverse)
            .toArray();
        const ring = (points: number[][], z: number) =>
          line([...points, points[0]].map(([x, y]) => world(x, y, z)));
        const centre = [left + w / 2, top + h / 2];
        const cameraBox = [
          [-1, -1],
          [1, -1],
          [1, 1],
          [-1, 1],
        ].map(([x, y]) => [centre[0] + w * x * 0.055, centre[1] + h * y * 0.055]);
        ring(cameraBox, -1);
        const origin = world(centre[0], centre[1], -1);
        const direction = new THREE.Vector3()
          .fromArray(world(centre[0], centre[1], 1))
          .sub(new THREE.Vector3().fromArray(origin));
        const tip = new THREE.Vector3()
          .fromArray(origin)
          .addScaledVector(direction, -0.045)
          .toArray();
        for (const [x, y] of cameraBox) line([tip, world(x, y, -1)]);
        shapes.push({
          type: 'line',
          points: [
            tip,
            new THREE.Vector3().fromArray(origin).addScaledVector(direction, 0.15).toArray(),
          ],
          arrows: 'end',
          style,
        });
        if (!query) continue;
        const [x, y, r, b] = query;
        const boundary = radius
          ? Array.from({ length: 32 }, (_, i) => [
              (pixel ? pixel[0] + 0.5 : (x + r) / 2) + radius * Math.cos((i * Math.PI) / 16),
              (pixel ? pixel[1] + 0.5 : (y + b) / 2) + radius * Math.sin((i * Math.PI) / 16),
            ])
          : r === x + 1 && b === y + 1
            ? [[x + 0.5, y + 0.5]]
            : [
                [x, y],
                [r, y],
                [r, b],
                [x, b],
              ];
        if (boundary.length > 1) {
          ring(boundary, -1);
          ring(boundary, 1);
        }
        for (const [i, [u, v]] of boundary.entries())
          if (i % Math.max(1, boundary.length / 4) === 0) line([world(u, v, -1), world(u, v, 1)]);
      }
      for (const { model, path, record, color, point } of selected) {
        const instance = picks.instance(model, path);
        const placed = instance?.body.instances.find((i) => i.path === path);
        if (!instance || !placed?.shown || placed.excludedFaces.has(record)) continue;
        if (record.startsWith('Face(')) {
          for (const shape of faceHighlights(picks, [{ model, path, faceId: record }], color))
            shapes.push(shape);
        } else {
          const edge = instance.body.edges.get(record);
          if (edge) {
            const points: [number, number, number][] = [];
            for (let i = 0; i < edge.points.length; i += 3)
              points.push(
                new THREE.Vector3()
                  .fromArray(edge.points, i)
                  .applyMatrix4(new THREE.Matrix4().fromArray(instance.matrix))
                  .toArray(),
              );
            shapes.push({ type: 'line', points, style: { ...style, color, width: 4 } });
          }
        }
        shapes.push({ type: 'point', position: point, diameter: 9, style: { ...style, color } });
      }
      port.setOverlay('golf-exploration', shapes.length ? shapes : null);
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
                // Freed after the next draw, so an overlay drawn in this one's place, such as the
                // next selected face's, shares its shader programs instead of compiling them again.
                scene.retire(material);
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
      faceIds.invalidate();
      sectionHandle = false;
      updateTouchAction();
      scene.setSections(
        plane
          ? [{ plane, models: null, cap: null, keepEdges: false, show: false, outline: null }]
          : [],
      );
    },
    setSections(list, update) {
      epoch++;
      faceIds.invalidate();
      sectionHandle = list.some((section) => section.handle);
      updateTouchAction();
      scene.setSections(list, update);
    },
    onContext(handler) {
      scene.onContext = (lost) => {
        faceIds.invalidate();
        handler(lost);
      };
    },
    onDraw(handler) {
      scene.onDraw = handler;
    },
    setSectionUi(host) {
      controls.setSectionUi(host);
    },
    refreshSectionUi(open) {
      controls.refreshSectionUi(open);
      scene.redraw();
    },
    cancelSection() {
      return false;
    },
    sectionPivot(index) {
      scene.prepareSections();
      return scene.sections.pivot(index);
    },
    onSectionPress(handler) {
      if (scene.sections.handles) scene.sections.handles.onPress = handler;
    },
    onSectionMove(move) {
      if (scene.sections.handles)
        scene.sections.handles.onMove = (index, plane, final, pivot, key) => {
          faceIds.invalidate();
          move(index, plane, final, pivot, key);
        };
    },
    referenceGizmoBusy: () => references.busy(),
    onReferenceGizmoBusyChange(callback) {
      referenceBusyChange = callback;
    },
    setReferenceGizmos(gizmos) {
      const next = gizmos[0];
      if (
        transforms.activeClaim?.kind === 'reference-gizmo' &&
        (activeGizmo?.name !== next?.name || activeGizmo?.kind !== next?.kind) &&
        transforms.cancel()
      )
        handleCancelled();
      references.set(gizmos);
      referenceHandle = gizmos.length > 0;
      updateTouchAction();
      activeGizmo = next && { name: next.name, kind: next.kind };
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
    onToolRequest(handler) {
      toolRequest = handler;
    },
    setMeasureSelection(faces, force) {
      controls.setSelection(faces, force);
    },
    onMeasureClear(handler) {
      clearSelection = handler;
    },
    cancelMeasure() {
      return controls.cancelMeasure();
    },
    isMeasureActive() {
      return controls.measuring;
    },
    setInspector(inspect) {
      controls.setInspector(inspect);
    },
    setAssemblyTree(on, tree, preview) {
      assembly ??= new AssemblyTreePanel(holder, tree, preview);
      assembly.show(on);
      assembly.refresh();
    },
    refreshAssemblyTree() {
      assembly?.refresh();
    },
    setTreeHover(target) {
      assembly?.setHover(target);
    },
    setViewCube(on, camera, actions) {
      if (on && !cube) {
        if (!host) {
          host = new SceneCubeHost(holder, scene, camera, actions);
          host.requestTheme = themeRequest;
          host.requestEdgeDisplay = edgeDisplayRequest;
          host.edgeDisplay = edgeDisplay;
          host.applyTheme(theme);
        }
        cube = new ViewCube(host);
        cube.mountMeasurement(controls.measure);
        cube.mountReferences(controls.reference);
        cube.mountSection(controls.section);
        controls.show(true, camera, actions);
        controls.element.style.display = 'none';
        controls.setMeasure(measuring);
      } else if (!on && cube) {
        controls.show(false);
        cube.dispose();
        controls.element.append(controls.measure, controls.reference, controls.section);
        controls.element.style.display = '';
        cube = undefined;
      }
      scene.redraw();
    },
    rect() {
      const r = canvas.getBoundingClientRect();
      return { left: r.left, top: r.top, width: r.width, height: r.height };
    },
    currentPose: () => drawnCamera(scene.camera),
    frameState: () => ({ epoch, dpr: scene.renderer.getPixelRatio() }),
    framePicker(state, width, height) {
      const source = new PickScene();
      const restore = scene.beginCapture();
      try {
        for (const [key, body] of picks.bodies) source.bodies.set(key, { ...body });
      } finally {
        restore();
      }
      const rect = { left: 0, top: 0, width, height };
      return {
        path: (hit) =>
          previewPath(source, hit, state, rect, (point) => scene.sections.keeps(hit.model, point)),
        cast(x, y, radius, through) {
          const all = kept(pickAt(source, state, x, y, rect, radius));
          const cap = !through && capUnder(state, all, source);
          return (cap ? all.filter((hit) => hit.depth < cap.depth) : all).map((hit) =>
            source.authored(outside(hit)),
          );
        },
      };
    },
    pickAt: (state, x, y) => {
      const all = kept(pickAt(picks, state, x, y, port.rect()));
      const cap = capUnder(state, all);
      const hits = (cap ? all.filter((hit) => hit.depth < cap.depth) : all).map((hit) =>
        picks.authored(outside(hit)),
      );
      if (hits.some((hit) => hit.kind === 'face')) return hits;
      // The scene checks the visible line against all drawn surfaces, including unpickable ones.
      const contour = scene.contourHit(x, y, port.rect());
      if (!contour) return hits;
      const instance = picks.bodies.get(`${contour.model}\u0000${contour.body}`)?.instances[
        contour.instance
      ];
      if (!instance?.pickable || !instance.drawn) return hits;
      const depth =
        state.projection === 'perspective'
          ? Math.hypot(...contour.point.map((v, i) => v - scene.camera.position.getComponent(i)))
          : contour.point.reduce(
              (sum, v, i) => sum + (v - state.target[i]) * state.direction[i],
              0,
            );
      if (cap && depth >= cap.depth) return hits;
      return [
        {
          model: contour.model,
          instance: instance.path,
          kind: 'face',
          id: contour.face,
          point: contour.point,
          depth,
        },
        ...hits,
      ];
    },
    capAt: (state, x, y) => {
      const cap = capUnder(state, kept(pickAt(picks, state, x, y, port.rect())));
      return (
        cap && {
          model: cap.model,
          path: cap.path,
          section: cap.section,
          point: new Vec3(...cap.point),
          normal: new Vec3(...cap.normal),
        }
      );
    },
    setHoverCap(cap, color) {
      const located = cap && picks.locate(cap.model, cap.path);
      scene.setHighlightCaps(
        'hover',
        cap && located ? [{ model: cap.model, ...located, section: cap.section, color }] : [],
      );
    },
    pickSurface: (state, x, y) => {
      const cap = port.capAt?.(state, x, y);
      if (cap)
        return {
          model: cap.model,
          instance: cap.path,
          id: '',
          point: cap.point,
          normal: cap.normal,
        };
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
    pickRay: (origin, direction) =>
      kept(pickRay(picks, origin, direction)).map((hit) => picks.authored(hit)),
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
    setSelectionLook(faces, caps) {
      selectionLook = { faces, caps };
      drawSelectionLook();
    },
    setHover(face, color, style) {
      const boxed = face ? boxFaces([face]) : [];
      const located = face && picks.locate(face.model, face.path);
      scene.setHighlightCuts(
        'hover',
        face && located ? [{ model: face.model, ...located, face: face.faceId, color }] : [],
      );
      temporaryContours('hover', boxed, color);
      temporaryEdges('hover', boxed, style ? [style] : []);
      // In the surface grid look, the face's lines take the colour too.
      const grid = face !== null && scene.gridOn;
      scene.setGridTints('hover', grid ? gridTints([face], color) : null);
      setFaceOverlays('hover\u0000', face ? [face] : [], (faces) => [
        ...(scene.highlightFill
          ? faceHighlights(picks, faces, color).map((shape) => ({
              ...shape,
              style: { ...shape.style, opacity: 0.5, depth: 'offset' as const },
            }))
          : []),
        ...(style?.shape === 'tube'
          ? []
          : faceEdgeLines(picks, boxFaces(faces), color).map((shape) => ({
              ...shape,
              style: { ...shape.style, onTop: true },
            }))),
      ]);
    },
    setBoxPreview(faces, color, styles = []) {
      // A move that changes neither the faces, their colour, their curve styles nor the bodies
      // draws the same lines and tubes.
      const key = faces?.length
        ? [
            picks.version,
            color,
            JSON.stringify(styles),
            ...faces.map((f) => `${f.model}\u0000${f.instance}\u0000${f.id}`),
          ].join('\u0001')
        : null;
      if (key === boxPreviewKey) return;
      boxPreviewKey = key;
      temporaryContours('box', faces ?? [], color);
      temporaryEdges('box', faces ?? [], styles);
      if (!faces?.length) {
        port.setOverlay('box-preview', null);
        return;
      }
      const shapes = faceEdgeLines(
        picks,
        faces.filter((_, i) => styles[i]?.shape !== 'tube'),
        color,
      );
      port.setOverlay('box-preview', shapes.length ? shapes : null);
    },
    setSelectionBox(box) {
      hint.setBoxDrag(box !== null);
      if (!box) {
        faceIds.end();
        selectionBox?.remove();
        selectionBox = undefined;
        return;
      }
      if (!selectionBox) {
        faceIds.begin();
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
    showScanLabel(kind, label) {
      scanLabel?.remove();
      scanLabel = undefined;
      if (label) {
        scanLabel = topLabel('golf-scan-label', label);
        scanLabel.dataset.kind = kind;
      }
      syncStatus();
    },
    showStatusLabel(label) {
      statusLabel?.remove();
      statusLabel = label ? topLabel('golf-status-label', label) : undefined;
      syncStatus();
    },
    startScan(kind, items, edgeColor, label) {
      scanLine?.remove();
      port.showScanLabel?.(kind, label);
      scanLine = document.createElement('div');
      scanLine.className = 'golf-scan-line';
      scanLine.setAttribute('aria-hidden', 'true');
      // The page's primary colour, as the live pages name it, or the report theme's.
      scanLine.style.cssText =
        'position:absolute;top:0;bottom:0;left:0;width:2px;pointer-events:none;z-index:2;' +
        'background:var(--primary, #1b1fe6)';
      holder.append(scanLine);
      scene.startScan(kind, items, edgeColor);
    },
    moveScan(position) {
      if (scanLine) scanLine.style.left = `${position * 100}%`;
      scene.moveScan(position);
    },
    endScan() {
      scanLine?.remove();
      scanLine = undefined;
      scanLabel?.remove();
      scanLabel = undefined;
      syncStatus();
      scene.endScan();
    },
    capture: (options) => capture(scene, options),
    captureFrame: (options) => captureFrame(scene, options),
    three: () => ({ THREE, scene: scene.three, camera: scene.camera, renderer: scene.renderer }),
    onInput(next) {
      handler = next;
    },
    probeHandle(at) {
      return transforms.probe(at);
    },
    beginHandle(claim, event) {
      transforms.begin(claim, event);
    },
    updateHandle(event) {
      transforms.update(event);
    },
    endHandle(event, cancel) {
      transforms.end(event, cancel);
    },
    cancelHandle() {
      return transforms.cancel();
    },
    onHandleCancelled(callback) {
      handleCancelled = callback;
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
      statusLabel?.remove();
      stopDotReferences?.();
      dots?.dispose();
      badges?.dispose();
      hint.dispose();
      ruler.dispose();
      cube?.dispose();
      assembly?.dispose();
      controls.dispose();
      host?.dispose();
      input.detach();
      rings.dispose();
      transforms.dispose();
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
