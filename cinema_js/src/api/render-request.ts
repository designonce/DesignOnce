// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A render request, as golf-live's `render` takes it, applied to a viewer: the parts drawn, faint
// and hidden, the faces and edges highlighted in the look's colour, the edges behind faces, and
// cameras framed as golf_render frames its views. The field names are those of the request. A part
// with highlighted faces is drawn faint, with those faces solid on both sides, so faces inside it
// show, unless the request names it in `opaque` or a section view cuts it.
//
// A section view is purely visual: each plane `[nx, ny, nz, d]` keeps `n·p >= d`, and with two or
// three planes only what is below all of them is cut away. Closed bodies get a cap in the look's
// `sectionFill`, outlined in its `sectionEdge`; `section_ghost` draws what is cut away faintly.

import type { Camera } from '../core/camera.ts';
import { invalid } from '../core/errors.ts';
import { look } from '../core/look.ts';
import type { OccurrenceRef } from '../core/occurrence.ts';
import type { ViewerOptions } from '../core/options.ts';
import type { StyleOptions } from '../core/style.ts';
import type { Box, ViewName } from '../core/views.ts';
import type { DisplayRecord } from '../transfer/read.ts';
import { Instance, type Model } from './model.ts';
import type { Section } from './section.ts';
import type { CaptureTile, Viewer } from './viewer.ts';

export type { DisplayRecord } from '../transfer/read.ts';

/** A highlighted face of a part drawn faint: solid, and seen from either side. */
const FOCUSED_FACE = { color: look.highlight, opacity: 1, side: 'double' } as const;

export type RenderRequest = {
  /** The parts to draw; all when left out. */
  parts?: string[];
  /** Parts not to draw. */
  hidden?: string[];
  /** Parts to draw see-through. */
  faint?: string[];
  /**
   * Face and edge ids to draw in the highlight colour, such as `Face(3v1)` and `Edge(2v1)`: for
   * every part, or by part name.
   */
  highlight?: string[] | Record<string, string[]>;
  /**
   * Colours for highlighted faces and edges, by part name: each id drawn in its own colour, linear
   * RGB from 0 to 1, in place of the highlight colour. The ids are highlighted even when
   * `highlight` leaves them out.
   */
  highlight_colours?: Record<string, Array<{ id: string; colour: number[] }>>;
  /** Parts with highlighted faces to draw solid, not faint. */
  opaque?: string[];
  /** Parts to frame the views on. */
  frame?: string[];
  /** A box to frame the views on, `[x0, y0, z0, x1, y1, z1]` in millimetres. */
  frame_box?: number[];
  /** Width and height of the captured image, for framing its aspect. */
  size?: number[];
  /** Whether the edges behind faces are drawn too. */
  show_hidden_edges?: boolean;
  /**
   * A section view: up to three planes `[nx, ny, nz, d]`, each keeping `n·p >= d`. With two or
   * three, only what is below all of them is cut away.
   */
  section?: number[][];
  /** Whether what the section view cuts away is drawn faint. */
  section_ghost?: boolean;
  /**
   * The parts the section view cuts, as golf-live decided from their meshes. When left out, a
   * part is cut when the section cuts its bounding box.
   */
  cut?: string[];
  /** Hatch the cut stock in interactive inspection views. */
  section_hatch?: boolean;
  /** The views `captureRender` captures: named views or directions to look along. */
  views?: Array<ViewName | number[]>;
  /** Whether `captureRender` tiles its views on one image. */
  sheet?: boolean;
  /**
   * The placement each part name draws, by its occurrence. With it, every instance of that
   * placement, one for each of its bodies, sheets and wireframes, takes the name, whatever its own;
   * an instance of no placement named is not drawn.
   */
  occurrences?: Record<string, OccurrenceRef>;
};

/** A drawn instance: the request's part name for it and its placement. */
export type RenderOwner = { part: string; occurrence: OccurrenceRef | null };

/** The most planes a section view has, as golf-live's `render` takes. */
export const MAX_SECTION_PLANES = 3;

export type RenderScene = {
  /** The instances drawn. */
  visible: Instance[];
  /** Each instance drawn, in `visible`'s order, with its part name and placement. */
  owners: RenderOwner[];
  /** The instances drawn that the section view cuts. */
  clipped: Instance[];
  /** A camera on `view`, a named view or the direction to look along, framed as the request asks. */
  camera(view: ViewName | readonly number[]): Camera;
  /**
   * Takes the request's styles, hidden edges and section view off again: each style option it set
   * goes back to what the target had before, unless other code changed it since, and the hidden
   * edges to whether they were drawn before. Once the model was removed or loaded again, only the
   * section view and the hidden edges come off: the styles went with the model.
   */
  clear(): void;
};

/** A fit target that always has a box. */
type BoxTarget = { bounds(): Box };

function fitFrameBox(camera: Camera, box: Box, size: number[] | undefined): void {
  // The tight fit below holds for parallel rays only. A perspective camera, which a request's camera
  // takes from the viewer, fits the box's bounding sphere instead, so its near side stays in view.
  if (camera.projection === 'perspective') {
    camera.fit({ bounds: () => box });
    return;
  }
  const direction = camera.direction;
  const up = camera.up.toArray();
  const cross = [
    direction[1] * up[2] - direction[2] * up[1],
    direction[2] * up[0] - direction[0] * up[2],
    direction[0] * up[1] - direction[1] * up[0],
  ];
  const length = Math.hypot(...cross);
  const right = cross.map((v) => v / length);
  const vertical = [
    right[1] * direction[2] - right[2] * direction[1],
    right[2] * direction[0] - right[0] * direction[2],
    right[0] * direction[1] - right[1] * direction[0],
  ];
  const spans = box.max.map((v, i) => v - box.min[i]);
  const width = spans.reduce((sum, span, i) => sum + Math.abs(right[i]) * span, 0);
  const height = spans.reduce((sum, span, i) => sum + Math.abs(vertical[i]) * span, 0);
  const [pixelsWide, pixelsHigh] = size ?? [800, 600];
  camera.target = box.min.map((v, i) => (v + box.max[i]) / 2) as [number, number, number];
  camera.height = Math.max(height, (width * pixelsHigh) / pixelsWide, 1e-9) / 0.9;
}

function boxOf(list: Instance[]): BoxTarget {
  return {
    bounds() {
      const min: [number, number, number] = [Infinity, Infinity, Infinity];
      const max: [number, number, number] = [-Infinity, -Infinity, -Infinity];
      for (const instance of list) {
        const b = instance.bounds();
        for (let k = 0; k < 3; k += 1) {
          min[k] = Math.min(min[k], b.min[k]);
          max[k] = Math.max(max[k], b.max[k]);
        }
      }
      const box: Box = min[0] <= max[0] ? { min, max } : { min: [0, 0, 0], max: [0, 0, 0] };
      return box;
    },
  };
}

/** Applies a model's transfer display record when it has one. */
export function applyModelDisplay(viewer: Viewer, model: Model): RenderScene | null {
  return model.display ? applyDisplay(viewer, model, model.display) : null;
}

/** Applies a transfer file's display record to `model`. */
export function applyDisplay(viewer: Viewer, model: Model, display: DisplayRecord): RenderScene {
  const scene = applyRender(
    viewer,
    model,
    {
      faint: display.parts.filter((part) => part.faint).map((part) => part.name),
      hidden: display.parts.filter((part) => part.hidden).map((part) => part.name),
      opaque: display.parts.filter((part) => part.opaque).map((part) => part.name),
      frame: display.frame,
      frame_box: display.frame_box ?? undefined,
      show_hidden_edges: display.show_hidden_edges,
      section: display.section,
      section_ghost: display.section_ghost,
    },
    display.parts,
  );
  viewer.camera.copy(scene.camera(display.view ?? viewer.camera.direction));
  return scene;
}

/** The text of an occurrence, unique to it. */
function occurrenceKey(reference: OccurrenceRef): string {
  return JSON.stringify([reference.root, reference.path]);
}

/**
 * A model's top-level instances, those `request` draws (its `parts`, less its `hidden`), and the
 * request's name for each instance: its placement's name with `occurrences`, else its own name.
 */
function renderParts(
  model: Model,
  request: RenderRequest,
): { all: Instance[]; visible: Instance[]; nameOf: (instance: Instance) => string | undefined } {
  const all = model.children.filter((n): n is Instance => n instanceof Instance);
  const byOccurrence = request.occurrences
    ? new Map(
        Object.entries(request.occurrences).map(([name, reference]) => {
          if (typeof reference?.root !== 'string' || !Array.isArray(reference.path))
            throw invalid('occurrences', 'needs a root and a path for each part');
          return [occurrenceKey(reference), name];
        }),
      )
    : undefined;
  const names = new Map(
    all.map((i) => {
      if (!byOccurrence) return [i, i.name];
      const reference = i.occurrenceRef;
      return [i, reference && byOccurrence.get(occurrenceKey(reference))];
    }),
  );
  const nameOf = (instance: Instance) => names.get(instance);
  const visible = all.filter((i) => {
    const name = nameOf(i);
    return (
      name !== undefined &&
      (!request.parts || request.parts.includes(name)) &&
      !request.hidden?.includes(name)
    );
  });
  return { all, visible, nameOf };
}

/** The cameras of a request, framed on its `frame_box`, its `frame` parts, else what it draws. */
function framing(
  viewer: Viewer,
  all: Instance[],
  visible: Instance[],
  request: RenderRequest,
  nameOf: (instance: Instance) => string | undefined,
): (view: ViewName | readonly number[]) => Camera {
  const framed = all.filter((i) => {
    const name = nameOf(i);
    return name !== undefined && request.frame?.includes(name);
  });
  const box = request.frame_box;
  const target: BoxTarget = box
    ? {
        bounds: () => ({
          min: [box[0], box[1], box[2]],
          max: [box[3], box[4], box[5]],
        }),
      }
    : boxOf(framed.length ? framed : visible.length ? visible : all);
  return (view) => {
    const camera = viewer.camera.clone();
    if (typeof view === 'string') {
      camera.setView(view, { fit: box || framed.length ? false : target });
      if (box || framed.length) fitFrameBox(camera, target.bounds(), request.size);
      return camera;
    }
    const length = Math.hypot(...view) || 1;
    const direction = view.map((v) => v / length);
    // The camera looks along `direction`, so it stands behind the box's middle against it.
    const { min, max } = target.bounds();
    const middle = min.map((v, i) => (v + max[i]) / 2);
    camera.set({
      position: middle.map((v, i) => v - direction[i] * 100) as [number, number, number],
      target: middle as [number, number, number],
      up: Math.abs(direction[2]) > 0.99 ? [0, 1, 0] : [0, 0, 1],
    });
    if (box || framed.length) fitFrameBox(camera, target.bounds(), request.size);
    else camera.fit(target);
    return camera;
  };
}

/**
 * The camera of `request`'s `view` of `model` (`iso` by default), framed as `applyRender`'s scene
 * frames it. It styles nothing and does not move the viewer's camera, so a page can learn where a
 * render looks without changing what the user sees.
 */
export function renderCamera(
  viewer: Viewer,
  model: Model,
  request: RenderRequest,
  view: ViewName | readonly number[] = 'iso',
): Camera {
  const { all, visible, nameOf } = renderParts(model, request);
  return framing(viewer, all, visible, request, nameOf)(view);
}

/** Applies `request` to `model`'s instances in `viewer`. */
export function applyRender(
  viewer: Viewer,
  model: Model,
  request: RenderRequest,
  partHighlights: Array<{ name: string; highlight: string[] }> = [],
): RenderScene {
  const { all, visible, nameOf } = renderParts(model, request);
  // Every visible instance has a name.
  const name = (instance: Instance) => nameOf(instance) as string;
  const planes = sectionPlanes(request.section);
  const clipped = visible.filter(
    (i) =>
      planes.length > 0 && (request.cut ? request.cut.includes(name(i)) : cuts(planes, i.bounds())),
  );
  const styled: Array<{ path: string; entity?: string; options: Record<string, unknown> | null }> =
    [];
  const style = (path: string, options: Record<string, unknown>, entity?: string) => {
    styled.push({ path, entity, options });
  };
  for (const instance of all) {
    if (!visible.includes(instance)) style(instance.path, { visible: false });
    else if (request.faint?.includes(name(instance)))
      style(instance.path, {
        opacity: look.faintOpacity,
        ...(clipped.includes(instance) ? { side: 'double' } : {}),
      });
    else if (clipped.includes(instance)) style(instance.path, { side: 'double' });
  }
  const everyPart = Array.isArray(request.highlight) ? request.highlight : [];
  const byPart = Array.isArray(request.highlight)
    ? partHighlights
    : [
        ...partHighlights,
        ...Object.entries(request.highlight ?? {}).map(([name, highlight]) => ({
          name,
          highlight,
        })),
      ];
  const colours = highlightColours(request.highlight_colours);
  for (const owner of visible) {
    const own = colours.get(name(owner)) ?? new Map<string, string>();
    const ids = [
      ...new Set([
        ...everyPart,
        ...byPart.filter((part) => part.name === name(owner)).flatMap((part) => part.highlight),
        ...own.keys(),
      ]),
    ];
    const colour = (id: string) => own.get(id) ?? look.highlight;
    const faces = ids.filter(
      (id) => id.startsWith('Face(') && (owner.faceRecords?.() ?? owner.faceIds).includes(id),
    );
    // A part a section view cuts already shows its inside, and faint would hide its cap.
    if (faces.length && !request.opaque?.includes(name(owner)) && !clipped.includes(owner)) {
      style(owner.path, { opacity: look.faintOpacity });
      for (const id of faces) style(owner.path, { ...FOCUSED_FACE, color: colour(id) }, id);
    } else {
      for (const id of faces)
        style(
          owner.path,
          {
            color: colour(id),
            opacity: 1,
            ...(clipped.includes(owner) ? { side: 'double' } : {}),
          },
          id,
        );
    }
    const others = ids.filter((id) => !id.startsWith('Face('));
    const edges = others.length ? owner.edgeIds : [];
    for (const id of others.filter((id) => edges.includes(owner.presentationId?.(id) ?? id))) {
      style(owner.path, { color: colour(id), strokeWidth: look.highlightWidth }, id);
    }
  }
  // Each styled target once, with the options the request set on it and what it had before.
  const targets = new Map<
    string,
    { path: string; entity?: string; keys: Set<string>; before: Record<string, unknown> }
  >();
  for (const { path, entity, options } of styled) {
    const key = `${path}\u0000${entity ?? ''}`;
    let target = targets.get(key);
    if (!target) {
      const before = { ...viewer.styles.own({ model: model.name, path, entity }) };
      target = { path, entity, keys: new Set(), before };
      targets.set(key, target);
    }
    for (const option of Object.keys(options ?? {})) target.keys.add(option);
  }
  const hiddenEdges = viewer.hiddenEdges;
  // The model as loaded now: once it is removed or loaded again, its styles are not the request's.
  const load = viewer.loadOf?.(model.name);
  viewer.applyStyles(model.name, styled);
  // The options as the style table keeps them, to tell whether other code changed them since.
  const set = new Map(
    [...targets].map(([key, { path, entity }]) => [
      key,
      { ...viewer.styles.own({ model: model.name, path, entity }) } as Record<string, unknown>,
    ]),
  );
  viewer.setHiddenEdges(request.show_hidden_edges === true);
  const sections: Section[] = planes.map((plane) =>
    viewer.addSection({
      plane,
      models: [model.name],
      color: look.sectionFill,
      hatch: request.section_hatch,
      outline: { color: look.sectionEdge, width: look.sectionEdgeWidth },
      union: true,
      ghost: request.section_ghost === true,
    }),
  );
  return {
    visible,
    // Read when a capture asks: an instance's placement is read from its model.
    get owners() {
      return visible.map((i) => ({ part: name(i), occurrence: i.occurrenceRef ?? null }));
    },
    clipped,
    camera: framing(viewer, all, visible, request, nameOf),
    clear() {
      for (const section of sections) section.remove();
      viewer.setHiddenEdges(hiddenEdges);
      if (load !== undefined && viewer.loadOf(model.name) !== load) return;
      const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
      for (const [key, { path, entity, keys, before }] of targets) {
        const where = { model: model.name, path, entity };
        const now = { ...viewer.styles.own(where) } as Record<string, unknown>;
        const ours = set.get(key) ?? {};
        for (const option of keys) {
          // A later change by other code stays.
          if (!same(now[option], ours[option])) continue;
          if (option in before) now[option] = before[option];
          else delete now[option];
        }
        viewer.styles.set(where, null);
        if (Object.keys(now).length > 0) viewer.styles.set(where, now as Partial<StyleOptions>);
      }
      if (targets.size) viewer.restyle(model.name);
    },
  };
}

/**
 * The way Cinema JS draws a render's pixels, as a pick replays it: the meshes, culling, depth and
 * edge rules. A change to what a pixel of a render shows gives a new number, and golf then refuses
 * to replay older images.
 */
export const RENDER_RECIPE = 1;
/** Coverage samples per pixel in a capture: its render target's multisampling. */
export const CAPTURE_SAMPLES = 4;

/** Renders' PNGs, with where each of their tiles is and the camera that drew it. */
export type RenderCapture = {
  images: Blob[];
  /** For each image, its tiles: one for a single view, one for each view of a sheet. */
  tiles: CaptureTile[][];
  /** {@link RENDER_RECIPE}. */
  recipe: number;
  /** {@link CAPTURE_SAMPLES}. */
  samples: number;
  /** Each instance drawn, with the request's part name for it and its placement. */
  owners: RenderOwner[];
};

/** The views a request captures: its own, else `iso`, or for a sheet `top`, `front`, `right` and `iso`. */
function requestViews(request: RenderRequest): Array<ViewName | number[]> {
  return request.views ?? (request.sheet ? ['top', 'front', 'right', 'iso'] : ['iso']);
}

/**
 * PNGs of `request`'s views of `scene`: one for each view, or with `sheet` one of all of them tiled.
 * The views are the request's, else `iso`, or for a sheet `top`, `front`, `right` and `iso`.
 */
export async function captureRender(
  viewer: Viewer,
  scene: RenderScene,
  request: RenderRequest,
  signal?: AbortSignal,
): Promise<Blob[]> {
  const [width, height] = request.size ?? [800, 600];
  const views = requestViews(request);
  if (request.sheet) {
    return [
      await viewer.capture({ views: views.map((view) => scene.camera(view)), width, height }),
    ];
  }
  const images: Blob[] = [];
  for (const view of views) {
    images.push(await viewer.capture({ camera: scene.camera(view), width, height }));
    signal?.throwIfAborted();
  }
  return images;
}

/**
 * The PNGs `captureRender` makes, with each tile's place and camera, as `golf render` records them
 * so that `golf pick` finds what a pixel shows.
 */
export async function captureRenderTiles(
  viewer: Viewer,
  scene: RenderScene,
  request: RenderRequest,
  signal?: AbortSignal,
): Promise<RenderCapture> {
  const [width, height] = request.size ?? [800, 600];
  const views = requestViews(request);
  const shots = request.sheet
    ? [await viewer.captureTiles({ views: views.map((view) => scene.camera(view)), width, height })]
    : [];
  if (!request.sheet) {
    for (const view of views) {
      shots.push(await viewer.captureTiles({ camera: scene.camera(view), width, height }));
      signal?.throwIfAborted();
    }
  }
  return {
    images: shots.map((shot) => shot.image),
    tiles: shots.map((shot) => shot.tiles),
    recipe: RENDER_RECIPE,
    samples: CAPTURE_SAMPLES,
    owners: scene.owners,
  };
}

/**
 * Loads a model into `viewer`, captures `request` of it as `captureRender` does, then removes the
 * model and the request's styles again. `theme` is set on the viewer first when given.
 */
export function drawRender(
  viewer: Viewer,
  source: Parameters<Viewer['load']>[0],
  request: RenderRequest,
  options: { theme?: ViewerOptions['theme']; signal?: AbortSignal } = {},
): Promise<Blob[]> {
  return drawWith(viewer, source, request, options, captureRender);
}

/**
 * Draws a model as `drawRender` does, and gives each image's tiles with the camera that drew them,
 * as `captureRenderTiles` does.
 */
export function drawRenderTiles(
  viewer: Viewer,
  source: Parameters<Viewer['load']>[0],
  request: RenderRequest,
  options: { theme?: ViewerOptions['theme']; signal?: AbortSignal } = {},
): Promise<RenderCapture> {
  return drawWith(viewer, source, request, options, captureRenderTiles);
}

async function drawWith<T>(
  viewer: Viewer,
  source: Parameters<Viewer['load']>[0],
  request: RenderRequest,
  { theme, signal }: { theme?: ViewerOptions['theme']; signal?: AbortSignal },
  draw: (
    viewer: Viewer,
    scene: RenderScene,
    request: RenderRequest,
    signal?: AbortSignal,
  ) => Promise<T>,
): Promise<T> {
  if (theme) viewer.set({ theme });
  const model = await viewer.load(source);
  let scene: RenderScene | undefined;
  try {
    signal?.throwIfAborted();
    scene = applyRender(viewer, model, request);
    return await draw(viewer, scene, request, signal);
  } finally {
    try {
      scene?.clear();
    } finally {
      // A viewer that shares its kernel with others leaves the model there otherwise.
      await model.remove().catch(() => {});
    }
  }
}

/**
 * A request's `highlight_colours` as sRGB hex by part name and id. Each colour needs three finite
 * linear components from 0 to 1.
 */
function highlightColours(
  colours: RenderRequest['highlight_colours'],
): Map<string, Map<string, string>> {
  const byPart = new Map<string, Map<string, string>>();
  for (const [part, list] of Object.entries(colours ?? {})) {
    if (!Array.isArray(list)) throw invalid('highlight_colours', 'needs a list for each part');
    const own = new Map<string, string>();
    for (const { id, colour } of list) {
      if (
        typeof id !== 'string' ||
        !Array.isArray(colour) ||
        colour.length !== 3 ||
        !colour.every((v) => Number.isFinite(v) && v >= 0 && v <= 1)
      ) {
        throw invalid('highlight_colours', 'needs an id and a linear colour [r, g, b] from 0 to 1');
      }
      own.set(id, linearToHex(colour));
    }
    byPart.set(part, own);
  }
  return byPart;
}

/** A linear RGB colour as sRGB hex, `#rrggbb`. */
export function linearToHex(colour: readonly number[]): string {
  const channel = (v: number) => {
    const s = v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055;
    return Math.round(Math.min(1, Math.max(0, s)) * 255)
      .toString(16)
      .padStart(2, '0');
  };
  return `#${colour.map(channel).join('')}`;
}

/** Checks a request's section planes, and gives them with normals of unit length. */
function sectionPlanes(section: readonly (readonly number[])[] | undefined): number[][] {
  if (section === undefined) return [];
  if (!Array.isArray(section) || section.length > MAX_SECTION_PLANES) {
    throw invalid('section', `needs at most ${MAX_SECTION_PLANES} planes`);
  }
  return section.map((plane) => {
    const length = Array.isArray(plane) ? Math.hypot(plane[0], plane[1], plane[2]) : 0;
    if (
      !Array.isArray(plane) ||
      plane.length !== 4 ||
      !plane.every(Number.isFinite) ||
      !(length > 0)
    ) {
      throw invalid('section', 'needs planes [nx, ny, nz, d] with a nonzero normal');
    }
    return plane.map((v) => v / length);
  });
}

/**
 * Whether the planes (unit normals) cut away part of `box`: whether some point of it is below all
 * of them. The points of the box below every plane make a convex region; it is empty unless one of
 * its corners exists, where three of the box's faces and the planes meet.
 */
export function cuts(planes: readonly (readonly number[])[], box: Box): boolean {
  if (!(box.min[0] <= box.max[0])) return false;
  // Each limit as `n·p <= d`: the box's six faces, and the side each plane cuts away.
  const limits: Array<[number[], number]> = [];
  for (let k = 0; k < 3; k += 1) {
    const axis = [0, 0, 0];
    axis[k] = 1;
    limits.push([axis, box.max[k]], [axis.map((v) => -v), -box.min[k]]);
  }
  const size = Math.hypot(...box.max.map((v, k) => v - box.min[k]));
  // A box that only touches a plane is not cut.
  const margin = 1e-6 * Math.max(size, 1);
  for (const p of planes) limits.push([p.slice(0, 3), p[3] - margin]);
  const inside = (p: number[]) =>
    limits.every(([n, d]) => n[0] * p[0] + n[1] * p[1] + n[2] * p[2] <= d + margin * 1e-3);
  for (let a = 0; a < limits.length; a += 1) {
    for (let b = a + 1; b < limits.length; b += 1) {
      for (let c = b + 1; c < limits.length; c += 1) {
        const p = meet(limits[a], limits[b], limits[c]);
        if (p && inside(p)) return true;
      }
    }
  }
  return false;
}

/** The point on three planes `n·p = d`, or `null` when they do not meet in one point. */
function meet(...rows: Array<[number[], number]>): number[] | null {
  const [[a, da], [b, db], [c, dc]] = rows;
  const cross = (u: number[], v: number[]) => [
    u[1] * v[2] - u[2] * v[1],
    u[2] * v[0] - u[0] * v[2],
    u[0] * v[1] - u[1] * v[0],
  ];
  const bc = cross(b, c);
  const det = a[0] * bc[0] + a[1] * bc[1] + a[2] * bc[2];
  if (Math.abs(det) < 1e-12) return null;
  const ca = cross(c, a);
  const ab = cross(a, b);
  return [0, 1, 2].map((k) => (da * bc[k] + db * ca[k] + dc * ab[k]) / det);
}
