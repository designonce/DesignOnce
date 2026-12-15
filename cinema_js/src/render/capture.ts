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
  try {
    // A `transparent` background makes the picture transparent too.
    const paper = scene.paper;
    const clear = options.alpha || (options.background === undefined && paper === 'transparent');
    background.set(options.background ?? (paper === 'transparent' ? '#000000' : paper));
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
  } finally {
    restoreLayers();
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
    return capture(scene, options);
  }
  // Encoded once the scene is as it was: a frame may draw while the PNG is made.
  return toPng(pixels, w, h);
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
    image.data.set(pixels.subarray((h - 1 - y) * row, (h - y) * row), y * row);
  }
  const canvas = new OffscreenCanvas(w, h);
  const context = canvas.getContext('2d');
  if (!context) {
    throw new Error('no 2D canvas for the capture');
  }
  context.putImageData(image, 0, 0);
  return canvas.convertToBlob({ type: 'image/png' });
}
