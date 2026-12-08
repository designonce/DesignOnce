// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the rigid-body and system-model playbacks share: the clock and loading the parts.

import { invalid } from '../core/errors.ts';
import type { Model } from './model.ts';
import type { Viewer } from './viewer.ts';

type Triple = [number, number, number];
type Quaternion = [number, number, number, number];

/** XYZ rotation angles in degrees, as `Model.style({ rotation })` takes, for a unit quaternion. */
export function rotationDegrees([x, y, z, w]: Quaternion): Triple {
  const m13 = 2 * (x * z + y * w);
  const ry = Math.asin(Math.max(-1, Math.min(1, m13)));
  const regular = Math.abs(m13) < 0.9999999;
  const rx = regular
    ? Math.atan2(2 * (x * w - y * z), 1 - 2 * (x * x + y * y))
    : Math.atan2(2 * (y * z + x * w), 1 - 2 * (x * x + z * z));
  const rz = regular ? Math.atan2(2 * (z * w - x * y), 1 - 2 * (y * y + z * z)) : 0;
  return [rx, ry, rz].map((r) => (r * 180) / Math.PI) as Triple;
}

/** The bytes of a part's `transfer` field: base64 text of a golf transfer file. */
export function transferBytes(transfer: string): Uint8Array {
  return Uint8Array.from(atob(transfer), (c) => c.charCodeAt(0));
}

/**
 * Loads one model per part. `source` turns a part into what `Viewer.load` takes; by default the
 * part's `transfer` is base64 text of a golf transfer file. On failure, removes the models it
 * loaded and throws.
 */
export async function loadPartModels<Part extends { name: string; transfer: string }>(
  viewer: Viewer,
  parts: readonly Part[],
  source: (part: Part) => Parameters<Viewer['load']>[0] = (part) => transferBytes(part.transfer),
): Promise<Map<string, Model>> {
  const models = new Map<string, Model>();
  try {
    for (const part of parts) models.set(part.name, await viewer.load(source(part)));
    return models;
  } catch (error) {
    await Promise.all([...models.values()].map((model) => model.remove()));
    throw error;
  }
}

/**
 * Play, pause, seek and change listeners over `[startTime, endTime]`. A subclass shows the time in
 * `apply`, which returns the time it showed (the request clamped to the range).
 */
export abstract class PlaybackClock {
  readonly startTime: number;
  readonly endTime: number;
  private time: number;
  private request: number | undefined;
  private disposed: boolean;
  private generation: number;
  private anchorTime = 0;
  private anchorWall = 0;
  private speed = 1;
  private readonly listeners: Set<(playback: this) => void>;
  private readonly name: string;

  protected constructor(name: string, startTime: number, endTime: number) {
    this.name = name;
    this.startTime = startTime;
    this.endTime = endTime;
    this.time = startTime;
    this.request = undefined;
    this.disposed = false;
    this.generation = 0;
    this.listeners = new Set();
  }

  /** Shows the recording at `seconds` and returns the time shown. */
  protected abstract apply(seconds: number): number;

  get currentTime(): number {
    return this.time;
  }
  get playing(): boolean {
    return this.request !== undefined;
  }
  protected get isDisposed(): boolean {
    return this.disposed;
  }

  /** Calls `listener` after every seek, play and pause. Returns a function that stops the calls. */
  onChange(listener: (playback: this) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  seek(seconds: number): void {
    if (this.disposed) throw invalid(`${this.name}.seek`, 'playback is disposed');
    this.time = this.apply(seconds);
    this.anchorTime = this.time;
    this.anchorWall = performance.now();
    this.changed();
  }

  play(speed = 1): void {
    if (this.disposed) throw invalid(`${this.name}.play`, 'playback is disposed');
    if (!Number.isFinite(speed) || speed <= 0)
      throw invalid(`${this.name}.play`, 'speed must be positive');
    this.pause();
    if (this.time >= this.endTime) this.seek(this.startTime);
    if (this.startTime === this.endTime) return;
    const generation = this.generation;
    this.anchorTime = this.time;
    this.anchorWall = performance.now();
    this.speed = speed;
    const tick = () => {
      if (!this.playing || generation !== this.generation) return;
      const next = this.anchorTime + ((performance.now() - this.anchorWall) * speed) / 1000;
      this.time = this.apply(next);
      this.changed();
      if (!this.playing || generation !== this.generation) return;
      if (this.time >= this.endTime) this.pause();
      else this.request = requestAnimationFrame(tick);
    };
    this.request = requestAnimationFrame(tick);
    this.changed();
  }

  pause(): void {
    if (this.playing && this.time < this.endTime)
      this.time = this.apply(
        this.anchorTime + ((performance.now() - this.anchorWall) * this.speed) / 1000,
      );
    this.generation += 1;
    if (this.request !== undefined) cancelAnimationFrame(this.request);
    this.request = undefined;
    this.changed();
  }

  /** Pauses, marks the playback disposed and drops the listeners. Returns false if it already was. */
  protected stop(): boolean {
    if (this.disposed) return false;
    this.pause();
    this.disposed = true;
    this.listeners.clear();
    return true;
  }

  private changed(): void {
    for (const listener of this.listeners) listener(this);
  }
}
