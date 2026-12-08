// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Ranges in one GPU buffer (DESIGN.md §7.4): each face of a body has a range of vertices and a range
// of indices, so a changed face is written in place, or moved to free room.

/** Gives out ranges of a buffer with a fixed capacity. -1 means no room. */
export class RangeAllocator {
  readonly capacity: number;
  /** Free ranges below `end`, as [start, count], sorted by start. */
  private spaces: Array<[number, number]> = [];
  private end = 0;

  constructor(capacity: number) {
    this.capacity = capacity;
  }

  /** The size of the freed ranges below the last range given out. */
  get wasted(): number {
    return this.spaces.reduce((sum, [, count]) => sum + count, 0);
  }

  /** The first range of `count` that is free, or -1. */
  allocate(count: number): number {
    if (count === 0) {
      return 0;
    }
    const i = this.spaces.findIndex(([, size]) => size >= count);
    if (i >= 0) {
      const [start, size] = this.spaces[i];
      if (size === count) {
        this.spaces.splice(i, 1);
      } else {
        this.spaces[i] = [start + count, size - count];
      }
      return start;
    }
    if (this.end + count > this.capacity) {
      return -1;
    }
    const start = this.end;
    this.end += count;
    return start;
  }

  /** Gives a range back. */
  free(start: number, count: number): void {
    if (count === 0) {
      return;
    }
    if (start + count === this.end) {
      this.end = start;
      // The free range before it may now end at `end` too.
      const last = this.spaces.at(-1);
      if (last && last[0] + last[1] === this.end) {
        this.end = last[0];
        this.spaces.pop();
      }
      return;
    }
    let i = this.spaces.findIndex(([s]) => s > start);
    if (i < 0) {
      i = this.spaces.length;
    }
    this.spaces.splice(i, 0, [start, count]);
    // Join with the neighbours it touches.
    const next = this.spaces[i + 1];
    if (next && start + count === next[0]) {
      this.spaces[i] = [start, count + next[1]];
      this.spaces.splice(i + 1, 1);
    }
    const before = this.spaces[i - 1];
    if (before && before[0] + before[1] === start) {
      this.spaces[i - 1] = [before[0], before[1] + this.spaces[i][1]];
      this.spaces.splice(i, 1);
    }
  }

  /** A range of a new size: in place when it fits, else new room and the old range freed. */
  resize(start: number, oldCount: number, newCount: number): number {
    if (newCount <= oldCount) {
      this.free(start + newCount, oldCount - newCount);
      return start;
    }
    if (start + oldCount === this.end && start + newCount <= this.capacity) {
      this.end = start + newCount;
      return start;
    }
    const moved = this.allocate(newCount);
    if (moved >= 0) {
      this.free(start, oldCount);
    }
    return moved;
  }
}
