// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { PlaybackClock } from '../../src/api/playback.ts';

test('elapsed wall time controls playback through stalls, seeks and speed changes', (t) => {
  let now = 0;
  let next: FrameRequestCallback = () => {};
  t.mock.method(performance, 'now', () => now);
  const request = globalThis.requestAnimationFrame;
  const cancel = globalThis.cancelAnimationFrame;
  globalThis.requestAnimationFrame = (callback) => {
    next = callback;
    return 1;
  };
  globalThis.cancelAnimationFrame = () => {};
  class Clock extends PlaybackClock {
    shown: number[] = [];
    constructor() {
      super('test', 0, 10);
    }
    protected apply(seconds: number): number {
      const time = Math.max(0, Math.min(10, seconds));
      this.shown.push(time);
      return time;
    }
  }
  try {
    const clock = new Clock();
    clock.play();
    now = 4000;
    // A queued frame's timestamp can precede execution of its callback.
    next(3000);
    assert.equal(clock.currentTime, 4);
    now = 10000;
    next(4000);
    assert.deepEqual(clock.shown, [4, 10]);
    assert.equal(clock.playing, false);
    clock.play();
    now = 11000;
    next(now);
    assert.equal(clock.currentTime, 1);
    clock.seek(6);
    now = 12000;
    next(now);
    assert.equal(clock.currentTime, 7);
    const stale = next;
    clock.play(2);
    now = 13000;
    stale(now);
    assert.equal(clock.currentTime, 7);
    next(now);
    assert.equal(clock.currentTime, 9);
    clock.pause();
    now = 20000;
    next(now);
    assert.equal(clock.currentTime, 9);
    clock.play();
    now = 21000;
    next(now);
    assert.equal(clock.currentTime, 10);
    assert.equal(clock.playing, false);
  } finally {
    globalThis.requestAnimationFrame = request;
    globalThis.cancelAnimationFrame = cancel;
  }
});
