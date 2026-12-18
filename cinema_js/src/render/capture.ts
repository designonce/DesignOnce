// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A picture of the scene as a PNG (DESIGN.md §5.8): drawn into its own render target, without the
// view cube or other overlays, and without moving the live camera.

import {
  type Color,
  OrthographicCamera,
  PerspectiveCamera,
  SRGBColorSpace,
  Color as ThreeColor,
  WebGLRenderTarget,
} from 'three';
import type { CapturedCamera, CapturedFrame } from '../api/port.ts';
import { type Camera, cameraState } from '../core/camera.ts';
import { invalid } from '../core/errors.ts';
import { placeCamera, type Scene } from './scene.ts';

export type CaptureOptions = {
  camera?: Camera;
  width?: number;
  height?: number;
  dpr?: number;
  background?: string;
  /** A transparent background: the picture's alpha is 0 where nothing is drawn. */
  alpha?: boolean;
};

/** Draws the scene once into a PNG of `width`×`height` CSS pixels times `dpr`. */
export async function capture(scene: Scene, options: CaptureOptions = {}): Promise<Blob> {
  return (await captureFrame(scene, options)).png;
}

/**
 * Draws the scene once into a PNG as `capture` does, and gives the camera it drew with: its pose
 * and lens at the picture's aspect, with the depth range fitted to what is shown.
 */
export async function captureFrame(
  scene: Scene,
  options: CaptureOptions = {},
): Promise<CapturedFrame> {
  const size = scene.size;
  const width = Math.round(options.width ?? size.width);
  const height = Math.round(options.height ?? size.height);
  const dpr = options.dpr ?? 1;
  if (!(width > 0 && height > 0 && dpr > 0)) {
    throw invalid('capture', 'width, height and dpr must be above 0');
  }
  const state = options.camera ? cameraState(options.camera) : scene.cameraState;
  if (!state) {
    throw invalid('capture', 'the viewer has no camera yet');
  }
  const w = Math.round(width * dpr);
  const h = Math.round(height * dpr);
  const camera =
    state.projection === 'perspective' ? new PerspectiveCamera() : new OrthographicCamera();
  placeCamera(camera, state, width / height);
  scene.fitDepth(camera, state);

  await waitForContext(scene);
  // A stencil buffer for the section caps.
  const target = new WebGLRenderTarget(w, h, {
    samples: 4,
    colorSpace: SRGBColorSpace,
    stencilBuffer: true,
  });
  const renderer = scene.renderer;
  const pixels = new Uint8Array(w * h * 4);
  const background = scene.three.background as Color;
  const saved = background.clone();
  const clearColor = renderer.getClearColor(new ThreeColor());
  const clearAlpha = renderer.getClearAlpha();
  const restoreLayers = scene.beginCapture();
  let used: CapturedCamera | undefined;
  try {
    // A `transparent` background makes the picture transparent too.
    const paper = scene.paper;
    const clear = options.alpha || (options.background === undefined && paper === 'transparent');
    const capturePaper = clear ? 'transparent' : (options.background ?? paper);
    scene.setGridPaper(capturePaper);
    background.set(capturePaper === 'transparent' ? '#000000' : capturePaper);
    if (clear) {
      // No background: the target clears to transparent black.
      scene.three.background = null;
      renderer.setClearColor(0x000000, 0);
    }
    // The sections first, so that a section outline they make takes the edge resolution.
    scene.prepareSections();
    scene.setEdgeResolution(w, h, dpr, camera);
    // Section handles are tools, as the view cube is: not in the picture.
    scene.sections.handles?.setVisible(false);
    const drawn = scene.drawInto(target, camera, w, h, dpr, state);
    renderer.readRenderTargetPixels(drawn.picture, 0, 0, w, h, pixels);
    drawn.dispose();
    used = drawnCamera(camera);
  } finally {
    restoreLayers();
    scene.setGridPaper(scene.paper);
    renderer.setRenderTarget(null);
    scene.sections.handles?.setVisible(true);
    scene.three.background = background;
    renderer.setClearColor(clearColor, clearAlpha);
    background.copy(saved);
    target.dispose();
    scene.redraw();
  }
  // A lost context reads as transparent black, not as an error. Draw again after it returns.
  if (renderer.getContext().isContextLost()) {
    await waitForContext(scene);
    return captureFrame(scene, options);
  }
  if (!used) throw new Error('the capture drew nothing');
  // Encoded once the scene is as it was: a frame may draw while the PNG is made.
  return { png: await toPng(pixels, w, h), camera: used, width: w, height: h };
}

/** The camera a picture was drawn with, as plain numbers. */
export function drawnCamera(camera: OrthographicCamera | PerspectiveCamera): CapturedCamera {
  camera.updateMatrixWorld();
  return {
    projection: camera instanceof PerspectiveCamera ? 'perspective' : 'orthographic',
    view: camera.matrixWorldInverse.toArray(),
    projectionMatrix: camera.projectionMatrix.toArray(),
    near: camera.near,
    far: camera.far,
  };
}

async function waitForContext(scene: Scene): Promise<void> {
  if (!scene.renderer.getContext().isContextLost()) return;
  const canvas = scene.renderer.domElement;
  await new Promise<void>((resolve, reject) => {
    const restored = () => {
      clearTimeout(timeout);
      resolve();
    };
    const timeout = setTimeout(() => {
      canvas.removeEventListener('webglcontextrestored', restored);
      reject(new Error('the WebGL context was not restored for capture'));
    }, 5000);
    canvas.addEventListener('webglcontextrestored', restored, { once: true });
  });
}

/** RGBA rows, bottom row first as WebGL gives them, as a PNG. */
async function toPng(pixels: Uint8Array, w: number, h: number): Promise<Blob> {
  const image = new ImageData(w, h);
  const row = w * 4;
  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < row; x += 4) {
      const source = (h - 1 - y) * row + x;
      const dest = y * row + x;
      const alpha = pixels[source + 3];
      image.data[dest + 3] = alpha;
      // The render target contains premultiplied RGB, but ImageData expects straight RGB.
      for (let channel = 0; channel < 3; channel += 1) {
        image.data[dest + channel] =
          alpha === 0
            ? 0
            : alpha === 255
              ? pixels[source + channel]
              : Math.min(255, Math.round((pixels[source + channel] * 255) / alpha));
      }
    }
  }
  const canvas = new OffscreenCanvas(w, h);
  const context = canvas.getContext('2d');
  if (!context) {
    throw new Error('no 2D canvas for the capture');
  }
  context.putImageData(image, 0, 0);
  return canvas.convertToBlob({ type: 'image/png' });
}
