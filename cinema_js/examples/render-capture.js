// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The renders of saved models that golf-live waits for, drawn by a viewer out of sight and sent to
// golf-live as PNGs. The live page and the stage both draw them; the page's own viewer, its models
// and its camera do not change.

import * as cinema from './cinema.js';

const { createViewer, renderCamera: framedCamera, look } = cinema;

/**
 * How long a page draws a saved model for. golf-live waits 25 seconds from when the render
 * finishes; the page starts later, so its limit is shorter and golf-live gets the page's reason.
 */
export const SAVED_CAPTURE_LIMIT_MS = 20000;

/** This page's name in its readiness and capture events, so golf-live tells pages apart. */
export const page = Math.random().toString(36).slice(2, 12);

/**
 * Whether a headless or automated browser shows this page. golf-live lets such a page draw
 * renders, but never counts it as the user viewing the page.
 */
export const headless =
  globalThis.navigator?.webdriver === true ||
  /HeadlessChrome/.test(globalThis.navigator?.userAgent ?? '');

/**
 * The event that says this page is open, whether it is hidden and whether it is headless.
 * golf-live counts a page as open for 5 seconds after each one; a hidden page draws nothing.
 */
export const readiness = () => ({ action: 'ready', page, hidden: document.hidden, headless });

/** This browser's WebGL renderer, once known. */
let renderer;

/**
 * Whether this browser's WebGL runs on the GPU (`hardware`) or on the CPU (`swiftshader`), or
 * `undefined` where it cannot tell. golf-live reports it for its headless browser.
 */
export function gpu() {
  if (renderer !== undefined) return renderer ?? undefined;
  renderer = null;
  try {
    const context =
      document.createElement('canvas').getContext('webgl2') ??
      document.createElement('canvas').getContext('webgl');
    const info = context?.getExtension('WEBGL_debug_renderer_info');
    const name = info && context.getParameter(info.UNMASKED_RENDERER_WEBGL);
    if (typeof name === 'string') renderer = /swiftshader/i.test(name) ? 'swiftshader' : 'hardware';
    context?.getExtension('WEBGL_lose_context')?.loseContext();
  } catch {
    // No WebGL: the render's own error says so.
  }
  return renderer ?? undefined;
}

/** The view a render's first image shows: its first view, else `top` for a sheet, else `iso`. */
export const renderView = (request) => request.views?.[0] ?? (request.sheet ? 'top' : 'iso');

/**
 * The camera of a render's first image of `model` in `viewer`, framed as the captures frame it.
 * Nothing in the viewer changes: not its styles, its hidden edges or its camera.
 */
export const renderCamera = (viewer, model, request) =>
  framedCamera(viewer, model, request, renderView(request));

/**
 * The styles that show a render's parts of `model` as its captures do, for `viewer.capture`'s
 * `style` option, which takes them off again: the parts it does not draw are hidden, and its faint
 * parts faint. Sections and highlights are left out.
 */
export function renderStyles(model, { parts, hidden, faint } = {}) {
  const instances = (model?.children ?? []).filter((node) => typeof node.faces === 'function');
  return instances.flatMap((instance) => {
    if ((parts && !parts.includes(instance.name)) || hidden?.includes(instance.name))
      return [{ target: instance, style: { visible: false } }];
    if (faint?.includes(instance.name))
      return [{ target: instance, style: { opacity: look.faintOpacity } }];
    return [];
  });
}

/**
 * What golf-live records of a render's images for `golf pick`, from `drawRenderTiles`: the recipe
 * Cinema JS drew with, its samples per pixel, each image's tiles with the camera that drew them,
 * and each instance drawn with its part name and placement.
 */
export const capture = ({ recipe, samples, tiles, owners }) => ({ recipe, samples, tiles, owners });

/**
 * Draws a render as `drawRender` does, and gives its images with what `capture` takes, or `null`
 * where this Cinema JS predates `drawRenderTiles`.
 */
async function drawImages(viewer, bytes, args, options) {
  if (cinema.drawRenderTiles) {
    const drawn = await cinema.drawRenderTiles(viewer, bytes, args, options);
    return { images: drawn.images, capture: capture(drawn) };
  }
  return { images: await cinema.drawRender(viewer, bytes, args, options), capture: null };
}

/** A PNG `Blob` as a data URL, as golf-live takes captures. */
export const dataUrl = (blob) =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

/**
 * Draws renders for a page on golf-live's local server. `event` posts to golf-live, `theme` gives
 * the theme to draw in, and `clock` gives `setTimeout` and `clearTimeout`. `page` and `headless`
 * replace this page's name and whether it is headless. A page the user sees draws the renders
 * golf-live waits for; a headless page draws only those golf-live gives to headless pages.
 */
export function createRenderCapture({
  event,
  theme,
  clock = globalThis,
  page: name = page,
  headless: automated = headless,
}) {
  /** The renders drawn already, so each is drawn once. */
  const started = new Set();
  /** The viewer that draws, made at the first render and kept. */
  let kept;

  /** Releases a viewer that drew saved models, and its WebGL context. */
  function close(drawer) {
    if (kept === drawer) kept = undefined;
    drawer.viewer?.dispose();
    drawer.stage.remove();
  }

  /** The viewer that draws saved models, sized for `args`. */
  function drawer(args) {
    const [width, height] = args.size || [800, 600];
    let stage = kept?.stage;
    if (!stage) {
      stage = document.createElement('div');
      stage.setAttribute('aria-hidden', 'true');
      document.body.append(stage);
    }
    stage.style.cssText = `position:fixed;left:-${width + 100}px;top:0;width:${width}px;height:${height}px;visibility:hidden;pointer-events:none`;
    // The shared kernel worker reads a saved model only when a render asks it about its faces.
    kept ??= {
      stage,
      viewer: createViewer(stage, { kernel: 'worker', preloadKernel: false }),
    };
    return kept;
  }

  async function draw(activity) {
    const controller = new AbortController();
    const { signal } = controller;
    let timer;
    const limit = new Promise((_, reject) => {
      timer = clock.setTimeout(() => {
        controller.abort();
        reject(
          new Error(
            `the page did not draw the saved model within ${SAVED_CAPTURE_LIMIT_MS / 1000} seconds`,
          ),
        );
      }, SAVED_CAPTURE_LIMIT_MS);
    });
    let used;
    try {
      const args = activity.result.resolved_render ?? activity.arguments;
      used = drawer(args);
      const drawing = (async () => {
        const response = await fetch(`./render-models/${activity.id}.golf-transfer`, {
          signal,
        });
        if (!response.ok)
          throw new Error(
            (await response.json().catch(() => ({}))).error ||
              `the saved model returned HTTP ${response.status}`,
          );
        const bytes = new Uint8Array(await response.arrayBuffer());
        signal.throwIfAborted();
        // The whole request, with the placements of its parts, which the session's record leaves
        // out; a golf-live without it gives the request the record holds.
        const request = await fetch(`./render-models/${activity.id}.request.json`, { signal })
          .then((answer) => (answer.ok ? answer.json() : null))
          .catch(() => null);
        signal.throwIfAborted();
        const drawn = await drawImages(used.viewer, bytes, request ?? args, {
          theme: theme(),
          signal,
        });
        return { images: await Promise.all(drawn.images.map(dataUrl)), capture: drawn.capture };
      })();
      // A drawing that runs out of time still uses its viewer: the next render makes another,
      // and this one is released after the drawing ends and its model leaves the kernel.
      drawing
        .catch(() => {})
        .then(() => {
          if (signal.aborted) close(used);
        });
      const { images, capture: layout } = await Promise.race([drawing, limit]);
      clock.clearTimeout(timer);
      await event({
        action: 'capture',
        page: name,
        activity: activity.id,
        images,
        ...(layout ? { capture: layout } : {}),
        headless: automated,
        ...(automated && gpu() ? { gpu: gpu() } : {}),
      });
    } catch (error) {
      if (signal.aborted && kept === used) kept = undefined;
      await event({
        action: 'capture',
        page: name,
        activity: activity.id,
        error: error.message,
      }).catch(() => {});
    } finally {
      clock.clearTimeout(timer);
    }
  }

  return {
    /**
     * The drawing of `activity`, to run once, when it is a render of a saved
     * model that golf-live waits for and this page has not drawn it; otherwise `undefined`.
     */
    next(activity) {
      if (activity?.tool !== 'render' || !activity.result?.model_fingerprint) return undefined;
      const key = activity.id;
      const wanted = automated ? activity.headless_capture : activity.awaits_capture;
      if (!wanted || started.has(key)) return undefined;
      started.add(key);
      // golf-live gives the render to another page if this one does not soon say it draws it, so
      // the page says so now, before the drawings queued ahead of this one end.
      void event({ action: 'drawing', page: name, activity: activity.id }).catch(() => {});
      return () => draw(activity);
    },
    /** Forgets the renders drawn, for a new run whose renders reuse their numbers. */
    reset() {
      started.clear();
    },
    /** Releases the viewer. */
    close() {
      if (kept) close(kept);
    },
  };
}
