// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  GpuContext,
  LEAST_LIMITS,
  type LimitSource,
  readLimits,
} from '../../src/render/gpu-context.ts';
import { StyleTexture } from '../../src/render/style-texture.ts';

/** A context with the given limits, which answers null to every query while `lost`. */
function fakeContext(texture: number, renderbuffer: number) {
  const gl = {
    lost: false,
    reads: 0,
    MAX_TEXTURE_SIZE: 0x0d33,
    MAX_RENDERBUFFER_SIZE: 0x84e8,
    isContextLost: () => gl.lost,
    getParameter: (name: number) => {
      gl.reads += 1;
      if (gl.lost) return null;
      return name === gl.MAX_TEXTURE_SIZE ? texture : renderbuffer;
    },
  };
  return gl as typeof gl & LimitSource;
}

test('limits are read from a context, and not from a lost one', () => {
  const gl = fakeContext(8192, 4096);
  assert.deepEqual(readLimits(gl), { maxTextureSize: 8192, maxRenderbufferSize: 4096 });
  gl.lost = true;
  assert.equal(readLimits(gl), undefined);
  // A context that is not yet known lost may still answer null.
  const nulls = { ...fakeContext(0, 0), isContextLost: () => false, getParameter: () => null };
  assert.equal(readLimits(nulls), undefined);
});

test('a lost context keeps its limits and is asked back; a restored one reads them again', () => {
  const canvas = new EventTarget();
  const gl = fakeContext(8192, 4096);
  const context = new GpuContext(canvas, gl);
  const changes: boolean[] = [];
  context.onChange = (lost) => changes.push(lost);
  assert.deepEqual(context.limits, { maxTextureSize: 8192, maxRenderbufferSize: 4096 });
  const readsWhenMade = gl.reads;

  gl.lost = true;
  const lost = new Event('webglcontextlost', { cancelable: true });
  canvas.dispatchEvent(lost);
  assert.equal(lost.defaultPrevented, true, 'without preventDefault the context never comes back');
  assert.equal(context.lost, true);
  assert.deepEqual(context.limits, { maxTextureSize: 8192, maxRenderbufferSize: 4096 });
  assert.equal(gl.reads, readsWhenMade, 'a lost context is not asked for its limits');

  gl.lost = false;
  const back = fakeContext(16384, 8192);
  gl.getParameter = back.getParameter;
  canvas.dispatchEvent(new Event('webglcontextrestored'));
  assert.equal(context.lost, false);
  assert.deepEqual(context.limits, { maxTextureSize: 16384, maxRenderbufferSize: 8192 });
  assert.deepEqual(changes, [true, false]);

  // Once disposed, a context lost on purpose is not asked back.
  context.dispose();
  const after = new Event('webglcontextlost', { cancelable: true });
  canvas.dispatchEvent(after);
  assert.equal(after.defaultPrevented, false);
  assert.deepEqual(changes, [true, false]);
});

test('a context lost as it is made has the least limits until it is back', () => {
  const canvas = new EventTarget();
  const gl = fakeContext(8192, 4096);
  gl.lost = true;
  const context = new GpuContext(canvas, gl);
  assert.deepEqual(context.limits, LEAST_LIMITS);
  gl.lost = false;
  canvas.dispatchEvent(new Event('webglcontextrestored'));
  assert.deepEqual(context.limits, { maxTextureSize: 8192, maxRenderbufferSize: 4096 });
});

test('a style texture grows to the limit it reads at each fit, without asking the context', () => {
  let limit = 4;
  const styles = new StyleTexture(() => limit);
  styles.fit(3, 1);
  styles.fit(4, 1);
  assert.equal(styles.texture.image.width, 4, 'doubling stops at the limit');
  assert.throws(() => styles.fit(5, 1), RangeError);
  // The context came back with a larger limit.
  limit = 8;
  styles.fit(5, 2);
  assert.deepEqual([styles.texture.image.width, styles.texture.image.height], [8, 2]);
  styles.dispose();
});
