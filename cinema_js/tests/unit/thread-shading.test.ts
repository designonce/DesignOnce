// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ThreadShade } from '../../src/kernel/mesh.ts';
import { ThreadTexture } from '../../src/render/thread-shading.ts';

test("a thread is written on its faces' columns, with a left hand's starts and a hole's flats", () => {
  const thread: ThreadShade = {
    id: 'Thread(1v1)',
    faces: ['Face(3v1)', 'Face(5v1)'],
    origin: [1, 2, 3],
    axis: [0, 0, 1],
    x: [1, 0, 0],
    pitch: 1.5,
    starts: 2,
    leftHand: true,
    phase: 0.25,
    extent: [-4, 6],
    external: false,
  };
  const columns: Record<string, number> = { 'Face(3v1)': 0, 'Face(5v1)': 2, 'Face(6v1)': 1 };
  const threads = new ThreadTexture();
  threads.set([thread], (id) => columns[id]);
  const { width, height, data } = threads.texture.image as {
    width: number;
    height: number;
    data: Float32Array;
  };
  assert.deepEqual([width, height], [3, 4]);
  const column = (c: number) =>
    [0, 1, 2, 3].map((row) => [...data.subarray((row * width + c) * 4, (row * width + c) * 4 + 4)]);
  const written = [
    [1, 2, 3, 1.5],
    [0, 0, 1, -2],
    [1, 0, 0, 1],
    // The flats' half widths, in pitches: a hole's crest is at the minor diameter.
    [-4, 6, 1 / 8, 1 / 16],
  ];
  assert.deepEqual(column(0), written);
  assert.deepEqual(column(2), written);
  // A face with no thread has a pitch of 0, which the shader leaves plain.
  assert.deepEqual(
    column(1),
    [0, 0, 0, 0].map(() => [0, 0, 0, 0]),
  );
  threads.set([], (id) => columns[id]);
  assert.deepEqual([threads.texture.image.width, threads.texture.image.height], [1, 4]);
  threads.dispose();
});
