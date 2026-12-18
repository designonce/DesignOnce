// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { CameraState } from '../core/camera.ts';
import { invalid } from '../core/errors.ts';
import { projector } from '../core/projection.ts';
import type { Hit } from '../render/pick.ts';
import type { FramePicker } from './port.ts';
import type { CaptureTile, ViewerHit } from './viewer.ts';

export type FrameQuery = {
  kind?: 'face' | 'edge' | 'vertex';
  tolerance?: number;
  all?: boolean;
  radius?: number;
  /** In golf explore, omit this probe from Live history. */
  record?: boolean;
};

export function capturedFrame(
  image: Blob,
  tile: CaptureTile,
  state: CameraState,
  { cast, path }: FramePicker,
  check: () => void,
  convert: (hit: Hit) => ViewerHit,
) {
  const [, , width, height] = tile.rect;
  const screen = projector(state, { width, height });
  const owned = new WeakMap<
    ViewerHit,
    { x: number; y: number; depth: number; occluded: boolean; hit: Hit }
  >();
  function location(x: number, y: number, end = false) {
    if (
      !Number.isInteger(x) ||
      !Number.isInteger(y) ||
      x < 0 ||
      y < 0 ||
      x >= width + Number(end) ||
      y >= height + Number(end)
    )
      throw invalid('frame', 'expected original PNG pixel coordinates');
  }
  function sample(x: number, y: number, options: FrameQuery) {
    const { kind = 'face', tolerance = 6, all = false } = options;
    const hits = cast(x, y, kind === 'face' ? -1 : tolerance, all);
    const candidates = hits.filter((h) => h.kind === kind);
    if (kind === 'face') return all ? candidates : candidates.slice(0, 1);
    const distance = (hit: Hit) => {
      const p = screen(hit.point);
      return Math.hypot(x - p.x, y - p.y);
    };
    const found = candidates
      .sort((a, b) => distance(a) - distance(b))
      .find((hit) => {
        const p = screen(hit.point);
        if (!p.visible || distance(hit) > tolerance) return false;
        const front = cast(p.x, p.y, -1, false)[0];
        return !front || screen(front.point).depth >= p.depth - state.height / height / 2;
      });
    return found ? [found] : [];
  }
  function wrap(hit: Hit, i: number) {
    const result = convert(hit);
    owned.set(result, { hit, ...screen(hit.point), occluded: i > 0 });
    return result;
  }
  function validate(options: FrameQuery) {
    check();
    if (
      !['face', 'edge', 'vertex'].includes(options.kind ?? 'face') ||
      (options.all &&
        ((options.kind && options.kind !== 'face') || options.radius !== undefined)) ||
      [options.tolerance, options.radius].some(
        (n) => n !== undefined && (!Number.isFinite(n) || n < 0),
      )
    )
      throw invalid('frame', 'invalid pick kind, radius or tolerance');
  }
  function area(
    left: number,
    top: number,
    right: number,
    bottom: number,
    options: FrameQuery,
    inside: (x: number, y: number) => boolean,
  ) {
    const seen = new Map<string, Hit>();
    const query = { ...options, tolerance: options.tolerance ?? 0.75 };
    for (let y = top; y < bottom; y++)
      for (let x = left; x < right; x++) {
        if (!inside(x, y)) continue;
        for (const hit of sample(x + 0.5, y + 0.5, query)) {
          const key = JSON.stringify([hit.model, hit.instance, hit.id]);
          if (!seen.has(key)) seen.set(key, hit);
        }
      }
    return Array.from(seen.values(), (hit) => wrap(hit, 0));
  }
  // Through rays can enter and leave the same curved face. Assign one colour per
  // placed entity, shared by the preview and Live.
  function colours(hits: readonly ViewerHit[]) {
    const palette = [
      '#00a0ff',
      '#f45f1d',
      '#2bbe6b',
      '#e746b8',
      '#8b5cf6',
      '#e3b000',
      '#068888',
      '#ef4444',
      '#3056c7',
      '#9bac14',
      '#913f77',
      '#b26a39',
    ];
    const used = new Map<string, string>();
    return hits.map((hit) => {
      const key = JSON.stringify([hit.model, hit.instance, hit.kind, hit.id ?? hit.point]);
      const colour = used.get(key) ?? palette[used.size % palette.length];
      used.set(key, colour);
      return colour;
    });
  }
  return {
    colours,
    image,
    width,
    height,
    camera: tile.camera,
    pick(x: number, y: number, options: FrameQuery = {}) {
      validate(options);
      location(x, y);
      const r = options.radius;
      if (r === undefined) return sample(x + 0.5, y + 0.5, options).map(wrap);
      const n = Math.floor(r);
      return area(
        Math.max(0, x - n),
        Math.max(0, y - n),
        Math.min(width, x + n + 1),
        Math.min(height, y + n + 1),
        options,
        (a, b) => Math.hypot(x - a, y - b) <= r,
      );
    },
    pickBox(x0: number, y0: number, x1: number, y1: number, options: FrameQuery = {}) {
      validate(options);
      location(x0, y0);
      location(x1, y1, true);
      if (x1 <= x0 || y1 <= y0 || options.all || options.radius !== undefined)
        throw invalid('frame', 'expected a nonempty half-open box');
      return area(x0, y0, x1, y1, options, () => true);
    },
    async preview(hits: readonly ViewerHit[]) {
      check();
      const points = hits.map((hit) => {
        const point = owned.get(hit);
        if (!point) throw invalid('frame', 'preview needs hits from this frame');
        return point;
      });
      const palette = colours(hits);
      const legend = points.map(({ depth, occluded }, hitIndex) => ({
        hitIndex,
        kind: hits[hitIndex].kind,
        instance: hits[hitIndex].instance,
        id: hits[hitIndex].id,
        depth,
        occluded,
        colour: palette[hitIndex],
      }));
      const bitmap = await createImageBitmap(image);
      const canvas = document.createElement('canvas');
      canvas.width = width;
      canvas.height = height;
      const ctx = canvas.getContext('2d');
      if (!ctx) throw invalid('preview', 'requires a 2D canvas');
      ctx.drawImage(bitmap, 0, 0);
      const png = (c: HTMLCanvasElement) =>
        new Promise<Blob>((resolve, reject) =>
          c.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('PNG encoding failed')))),
        );
      const through = points.some((p) => p.occluded);
      const sheet = document.createElement('canvas');
      sheet.width = 480;
      sheet.height = Math.min(12, points.length) * 256;
      const detail = sheet.getContext('2d');
      if (!detail) throw invalid('preview', 'requires a 2D canvas');
      points.forEach(({ x, y, hit, depth }, i) => {
        const radius = through ? 8 + 4 * i : 9;
        const shape = path(hit);
        const tint = (context: CanvasRenderingContext2D) => {
          context.save();
          context.fillStyle = context.strokeStyle = legend[i].colour;
          context.globalAlpha = hit.kind === 'face' ? 0.42 : 1;
          context.lineWidth = 4;
          if (hit.kind === 'edge') context.stroke(shape);
          else context.fill(shape);
          context.restore();
        };
        // Each crossing gets a clean image so front-face annotations never cover the rear.
        if (through && i < 12) {
          detail.save();
          detail.translate(0, i * 256);
          detail.fillStyle = '#16212d';
          detail.fillRect(0, 0, 480, 256);
          detail.fillStyle = '#fff';
          detail.font = 'bold 13px sans-serif';
          detail.fillText(
            `${i + 1} · ${hit.instance} ${hits[i].id?.split('@')[0] ?? hit.kind} · ${legend[i].occluded ? 'behind' : 'front'} · depth ${depth.toFixed(2)}`,
            8,
            17,
            464,
          );
          detail.beginPath();
          detail.rect(0, 24, 480, 232);
          detail.clip();
          const scale = Math.min(480 / width, 232 / height);
          detail.translate((480 - width * scale) / 2, 24 + (232 - height * scale) / 2);
          detail.scale(scale, scale);
          detail.drawImage(bitmap, 0, 0);
          tint(detail);
          detail.strokeStyle = legend[i].colour;
          detail.lineWidth = 2 / scale;
          const marker = 5 / scale;
          detail.strokeRect(x - marker, y - marker, 2 * marker, 2 * marker);
          detail.restore();
        }
        if (!legend[i].occluded) tint(ctx);
        ctx.beginPath();
        ctx.arc(x, y, radius, 0, Math.PI * 2);
        ctx.strokeStyle = '#111';
        ctx.lineWidth = 5;
        ctx.stroke();
        ctx.strokeStyle = legend[i].colour;
        ctx.lineWidth = 3;
        ctx.stroke();
        ctx.fillStyle = legend[i].colour;
        ctx.font = 'bold 15px sans-serif';
        ctx.fillText(String(i + 1), x + radius + 3, y - i * 15);
      });
      bitmap.close();
      const result = {
        image: await png(canvas),
        legend,
        through: through ? await png(sheet) : null,
        omitted: through ? Math.max(0, hits.length - 12) : 0,
      };
      check();
      return result;
    },
  };
}
