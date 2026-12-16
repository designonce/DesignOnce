// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The WebGL context a scene draws with, as the browser takes it away and gives it back (DESIGN.md
// §5.8, context loss). While the context is lost, a lost context answers every query with null or
// 0, so the limits that size textures and targets are read when the context is made and again when
// it is back, and the scene reads them from here. The lost event's default is prevented, so the
// browser may give the context back.

/** The context's limits that Cinema sizes its textures and targets by. */
export type GpuLimits = { maxTextureSize: number; maxRenderbufferSize: number };

/** The least limits WebGL 2 allows, for a context that is lost before they can be read. */
export const LEAST_LIMITS: GpuLimits = { maxTextureSize: 2048, maxRenderbufferSize: 2048 };

/** The part of a WebGL 2 context that `GpuContext` reads. */
export type LimitSource = Pick<
  WebGL2RenderingContext,
  'MAX_TEXTURE_SIZE' | 'MAX_RENDERBUFFER_SIZE' | 'getParameter' | 'isContextLost'
>;

/** The context's limits, or undefined when it is lost and cannot give them. */
export function readLimits(gl: LimitSource): GpuLimits | undefined {
  if (gl.isContextLost()) return undefined;
  const maxTextureSize = gl.getParameter(gl.MAX_TEXTURE_SIZE) as unknown;
  const maxRenderbufferSize = gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) as unknown;
  if (!isLimit(maxTextureSize) || !isLimit(maxRenderbufferSize)) return undefined;
  return { maxTextureSize, maxRenderbufferSize };
}

function isLimit(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1;
}

export class GpuContext {
  /** The limits as last read: kept while the context is lost. */
  limits: GpuLimits;
  /** Called after the context is lost (`true`) and after it is back and its limits read (`false`). */
  onChange: (lost: boolean) => void = () => {};
  private readonly gl: LimitSource;
  private readonly canvas: EventTarget;

  constructor(canvas: EventTarget, gl: LimitSource) {
    this.canvas = canvas;
    this.gl = gl;
    this.limits = readLimits(gl) ?? LEAST_LIMITS;
    canvas.addEventListener('webglcontextlost', this.lostListener);
    canvas.addEventListener('webglcontextrestored', this.restoredListener);
  }

  /** Whether the context is lost now: nothing must be drawn or read from it. */
  get lost(): boolean {
    return this.gl.isContextLost();
  }

  /** Stops listening, so a context lost on purpose after this is not asked back. */
  dispose(): void {
    this.canvas.removeEventListener('webglcontextlost', this.lostListener);
    this.canvas.removeEventListener('webglcontextrestored', this.restoredListener);
    this.onChange = () => {};
  }

  private readonly lostListener = (event: Event): void => {
    // Without this the browser never gives the context back.
    event.preventDefault();
    this.onChange(true);
  };

  private readonly restoredListener = (): void => {
    this.limits = readLimits(this.gl) ?? this.limits;
    this.onChange(false);
  };
}
