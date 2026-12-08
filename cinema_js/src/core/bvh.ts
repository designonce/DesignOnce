// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A bounding volume hierarchy over axis-aligned boxes in three dimensions: golf_bvh's design and
// contract (oss/golf/crates/golf_bvh), in TypeScript, so that the page can pick and measure on the
// drawn triangles without golf's kernel. golf's mesh bodies, curves and surfaces use golf_bvh over
// golf_spaces points; this takes the same boxes, as six numbers each.
//
// Each node holds up to four boxes side by side, each either an item or a child node. The boxes
// are stored in `f32`, relative to the middle of the box around them all and rounded outwards so
// that each holds the box it was made from. Distances are measured in `f64`.
//
// The contract, as golf_bvh's:
// - A stored box always holds the box it was made from. Boxes may be infinite, or empty with `min`
//   above `max`.
// - `visitWithin` and `overlapping` report every item whose stored box meets the query, so every
//   item whose own box does.
// - `find` gives an item whose box `accept` accepts and that passes the test, and tests no item
//   after it; `undefined` where none passes.
// - `nearest` gives the item whose stored box is nearest the point; `nearestBy` the nearest by the
//   caller's distance, given that it is never less than the distance to the item's stored box. A
//   NaN distance counts as infinite. Neither gives an item whose stored box is empty.

/** Boxes as six numbers each: `min` x, y, z, then `max` x, y, z. */
export type Boxes = ArrayLike<number>;
/** One box, as six numbers: `min` x, y, z, then `max` x, y, z. */
export type Box6 = Float64Array;

/** The most boxes a node holds. */
const WIDTH = 4;
/** A lane that holds nothing. A lane holding an item holds `-2 - item`; a child node, its index. */
const EMPTY = -1;
/** Moving a value by this fraction of itself, plus `TINY`, moves it past the nearest `f32`. */
const NUDGE = 2 ** -23;
const TINY = 2 ** -149;
const F32_MAX = 3.4028234663852886e38;
/** Rounding a stored `f32` back out to the box it holds, in `f64`. */
const F64_STEP = 2 ** -52;

const down = (x: number): number =>
  Number.isFinite(x) ? Math.fround(Math.min(x - Math.abs(x) * NUDGE - TINY, F32_MAX)) : x;
const up = (x: number): number =>
  Number.isFinite(x) ? Math.fround(Math.max(x + Math.abs(x) * NUDGE + TINY, -F32_MAX)) : x;
const downDistance = (d: number): number => Math.fround(Math.min(d * (1 - NUDGE) - TINY, F32_MAX));
const outDown = (x: number): number =>
  Number.isFinite(x) ? x - Math.abs(x) * F64_STEP - Number.MIN_VALUE : x;
const outUp = (x: number): number =>
  Number.isFinite(x) ? x + Math.abs(x) * F64_STEP + Number.MIN_VALUE : x;

/** The square of the distance from `p` to a box, 0 inside it. */
export function boxDistanceSquared(box: ArrayLike<number>, p: ArrayLike<number>): number {
  let sum = 0;
  for (let k = 0; k < 3; k++) {
    const gap = Math.max(box[k] - p[k], p[k] - box[3 + k], 0);
    sum += gap * gap;
  }
  return sum;
}

/**
 * Where the line `origin + t·direction` enters a box grown by `slack`, as the least `t` from 0 to
 * `far` inside it; `Infinity` where it misses. `direction` need not be of unit length.
 */
export function rayEnters(
  box: ArrayLike<number>,
  origin: ArrayLike<number>,
  direction: ArrayLike<number>,
  slack = 0,
  far = Infinity,
): number {
  let near = 0;
  let farT = far;
  for (let k = 0; k < 3; k++) {
    const lo = box[k] - slack;
    const hi = box[3 + k] + slack;
    if (lo > hi) return Infinity;
    const d = direction[k];
    if (d === 0) {
      if (origin[k] < lo || origin[k] > hi) return Infinity;
      continue;
    }
    let t0 = (lo - origin[k]) / d;
    let t1 = (hi - origin[k]) / d;
    if (t0 > t1) [t0, t1] = [t1, t0];
    if (t0 > near) near = t0;
    if (t1 < farT) farT = t1;
    if (near > farT) return Infinity;
  }
  return near;
}

export class Bvh {
  /** Each node's lanes' bounds, at `node * 12 + axis * 4 + lane`, relative to `origin`. */
  private min: Float32Array;
  private max: Float32Array;
  /** Each node's lanes, at `node * 4 + lane`: a child node, `-2 - item`, or `EMPTY`. */
  private lanes: Int32Array;
  private count = 0;
  /** The node and lane of each item, as `node * 4 + lane`. */
  private readonly places: Uint32Array;
  /** The middle of the finite bounds of every box. The nodes hold their boxes relative to it. */
  private readonly origin = [0, 0, 0];
  /** A box handed to `accept`, filled again for each lane. */
  private readonly scratch: Box6 = new Float64Array(6);

  /** A hierarchy over `boxes`, whose items are their indices. */
  constructor(boxes: Boxes) {
    const n = Math.floor(boxes.length / 6);
    this.places = new Uint32Array(n);
    const nodes = nodeCount(n);
    this.min = new Float32Array(nodes * 12).fill(Infinity);
    this.max = new Float32Array(nodes * 12).fill(-Infinity);
    this.lanes = new Int32Array(nodes * WIDTH).fill(EMPTY);
    for (let k = 0; k < 3; k++) {
      let low = Infinity;
      let high = -Infinity;
      for (let i = 0; i < n; i++) {
        for (const x of [boxes[i * 6 + k], boxes[i * 6 + 3 + k]]) {
          if (Number.isFinite(x)) {
            if (x < low) low = x;
            if (x > high) high = x;
          }
        }
      }
      this.origin[k] = low <= high ? (low + high) / 2 : 0;
    }
    if (n > 0) {
      const items = new Uint32Array(n);
      for (let i = 0; i < n; i++) items[i] = i;
      this.build(boxes, items, 0, n);
    }
  }

  get length(): number {
    return this.places.length;
  }

  /** The box of `item`, rounded outwards as it is stored. */
  aabb(item: number): Box6 {
    const place = this.places[item];
    return this.laneBox(Math.floor(place / WIDTH), place % WIDTH, new Float64Array(6));
  }

  /** Calls `visit` with every item whose stored box, grown by `slack`, holds `p`. */
  visitWithin(p: ArrayLike<number>, slack: number, visit: (item: number) => void): void {
    this.visit((box) => boxDistanceSquared(box, p) <= slack * slack, visit);
  }

  /** Calls `visit` with every item whose stored box overlaps `query`. */
  overlapping(query: ArrayLike<number>, visit: (item: number) => void): void {
    this.visit((box) => {
      for (let k = 0; k < 3; k++) {
        if (box[k] > query[3 + k] || query[k] > box[3 + k]) return false;
      }
      return true;
    }, visit);
  }

  /** The item whose stored box is nearest `p`; `undefined` where there is none or `p` has NaN. */
  nearest(p: ArrayLike<number>): number | undefined {
    return this.nearestBy(p, (item) => boxDistanceSquared(this.aabb(item), p));
  }

  /**
   * The item nearest `p` by `distanceSquared`, which must never be less than the square of the
   * distance from `p` to the item's box, and is taken as infinite where it is NaN.
   */
  nearestBy(p: ArrayLike<number>, distanceSquared: (item: number) => number): number | undefined {
    if (Number.isNaN(p[0]) || Number.isNaN(p[1]) || Number.isNaN(p[2])) return undefined;
    const measure = (item: number) => {
      const d = distanceSquared(item);
      return Number.isNaN(d) ? Infinity : d;
    };
    const local = [p[0] - this.origin[0], p[1] - this.origin[1], p[2] - this.origin[2]];
    let best: number | undefined;
    let bestDistance = Infinity;
    const stackNodes: number[] = [];
    const stackDistances: number[] = [];
    if (this.count > 0) {
      stackNodes.push(0);
      stackDistances.push(0);
    }
    const distances = [0, 0, 0, 0];
    while (stackNodes.length > 0) {
      const at = stackNodes.pop() as number;
      const nodeDistance = stackDistances.pop() as number;
      if (best !== undefined && nodeDistance >= bestDistance) continue;
      for (let lane = 0; lane < WIDTH; lane++) {
        let sum = 0;
        for (let k = 0; k < 3; k++) {
          const i = at * 12 + k * 4 + lane;
          const gap = Math.max(this.min[i] - local[k], local[k] - this.max[i], 0);
          sum += gap * gap;
        }
        distances[lane] = sum;
      }
      // The nearest item is measured first, as it is the likeliest to rule out the rest.
      let nearestItem = -1;
      for (let lane = 0; lane < WIDTH; lane++) {
        if (this.isVoid(at, lane) || this.lanes[at * WIDTH + lane] >= EMPTY) continue;
        if (nearestItem < 0 || distances[lane] < distances[nearestItem]) nearestItem = lane;
      }
      if (nearestItem >= 0 && (best === undefined || distances[nearestItem] < bestDistance)) {
        const item = -2 - this.lanes[at * WIDTH + nearestItem];
        const d = measure(item);
        if (best === undefined || d < bestDistance) {
          bestDistance = d;
          best = item;
        }
      }
      const first = stackNodes.length;
      for (let lane = 0; lane < WIDTH; lane++) {
        const entry = this.lanes[at * WIDTH + lane];
        if (
          this.isVoid(at, lane) ||
          lane === nearestItem ||
          (best !== undefined && distances[lane] >= bestDistance)
        ) {
          continue;
        }
        if (entry < EMPTY) {
          const item = -2 - entry;
          const d = measure(item);
          if (best === undefined || d < bestDistance) {
            bestDistance = d;
            best = item;
          }
        } else {
          stackNodes.push(entry);
          stackDistances.push(downDistance(distances[lane]));
        }
      }
      // The nearest child goes on top, so it is searched first.
      let nearest = -1;
      for (let i = first; i < stackNodes.length; i++) {
        if (nearest < 0 || stackDistances[i] < stackDistances[nearest]) nearest = i;
      }
      if (nearest >= 0) {
        const top = stackNodes.length - 1;
        [stackNodes[nearest], stackNodes[top]] = [stackNodes[top], stackNodes[nearest]];
        [stackDistances[nearest], stackDistances[top]] = [
          stackDistances[top],
          stackDistances[nearest],
        ];
      }
    }
    return best;
  }

  /**
   * Calls `visit` with every item whose box `accept` accepts. `accept` is also asked about the box
   * round each group of items, and the group is skipped where it refuses, so it must accept a box
   * whenever it accepts any box inside it. The box it is given is reused: it must not keep it.
   */
  visit(accept: (box: Box6) => boolean, visit: (item: number) => void): void {
    this.find(accept, (item) => {
      visit(item);
      return false;
    });
  }

  /** The first item whose box `accept` accepts and that passes `test`. */
  find(accept: (box: Box6) => boolean, test: (item: number) => boolean): number | undefined {
    const stack: number[] = this.count > 0 ? [0] : [];
    while (stack.length > 0) {
      const at = stack.pop() as number;
      for (let lane = 0; lane < WIDTH; lane++) {
        const entry = this.lanes[at * WIDTH + lane];
        if (entry === EMPTY || !accept(this.laneBox(at, lane, this.scratch))) continue;
        if (entry < EMPTY) {
          if (test(-2 - entry)) return -2 - entry;
        } else {
          stack.push(entry);
        }
      }
    }
    return undefined;
  }

  /**
   * The item nearest along the line `origin + t·direction`, `t` from 0 to `far`, by `hit`, which
   * gives the item's `t`, or `Infinity` where the line misses it; boxes the line misses, grown by
   * `slack`, are not asked. Groups are searched nearest first, and one entered past the best `t`
   * found is skipped.
   */
  castRay(
    origin: ArrayLike<number>,
    direction: ArrayLike<number>,
    hit: (item: number, far: number) => number,
    far = Infinity,
    slack = 0,
  ): { item: number; t: number } | undefined {
    let best: { item: number; t: number } | undefined;
    let bestT = far;
    const stackNodes: number[] = this.count > 0 ? [0] : [];
    const stackT: number[] = this.count > 0 ? [0] : [];
    while (stackNodes.length > 0) {
      const at = stackNodes.pop() as number;
      if ((stackT.pop() as number) > bestT) continue;
      const first = stackNodes.length;
      for (let lane = 0; lane < WIDTH; lane++) {
        const entry = this.lanes[at * WIDTH + lane];
        if (entry === EMPTY) continue;
        const enter = rayEnters(
          this.laneBox(at, lane, this.scratch),
          origin,
          direction,
          slack,
          bestT,
        );
        if (enter === Infinity) continue;
        if (entry < EMPTY) {
          const t = hit(-2 - entry, bestT);
          if (t !== Infinity && t <= bestT && (best === undefined || t < best.t)) {
            bestT = t;
            best = { item: -2 - entry, t };
          }
        } else {
          stackNodes.push(entry);
          stackT.push(enter);
        }
      }
      // The nearest child on top.
      let nearest = -1;
      for (let i = first; i < stackNodes.length; i++) {
        if (nearest < 0 || stackT[i] < stackT[nearest]) nearest = i;
      }
      if (nearest >= 0) {
        const top = stackNodes.length - 1;
        [stackNodes[nearest], stackNodes[top]] = [stackNodes[top], stackNodes[nearest]];
        [stackT[nearest], stackT[top]] = [stackT[top], stackT[nearest]];
      }
    }
    return best;
  }

  /** The box of a lane, moved back by the origin and rounded outwards again, into `out`. */
  private laneBox(node: number, lane: number, out: Box6): Box6 {
    for (let k = 0; k < 3; k++) {
      const i = node * 12 + k * 4 + lane;
      out[k] = outDown(this.origin[k] + this.min[i]);
      out[3 + k] = outUp(this.origin[k] + this.max[i]);
    }
    return out;
  }

  /** Whether a lane's box is empty along an axis, as an empty lane's is. */
  private isVoid(node: number, lane: number): boolean {
    for (let k = 0; k < 3; k++) {
      const i = node * 12 + k * 4 + lane;
      if (this.min[i] > this.max[i]) return true;
    }
    return false;
  }

  /** Adds a node over `items[start..end]` and its children, and returns its index. */
  private build(boxes: Boxes, items: Uint32Array, start: number, end: number): number {
    const at = this.count++;
    const { sizes, count } = groups(end - start, (from, to, first) =>
      halve(boxes, items, start + from, start + to, start + from + first),
    );
    let from = start;
    for (let lane = 0; lane < count; lane++) {
      const size = sizes[lane];
      const low = [Infinity, Infinity, Infinity];
      const high = [-Infinity, -Infinity, -Infinity];
      for (let i = from; i < from + size; i++) {
        const b = items[i] * 6;
        for (let k = 0; k < 3; k++) {
          if (boxes[b + k] < low[k]) low[k] = boxes[b + k];
          if (boxes[b + 3 + k] > high[k]) high[k] = boxes[b + 3 + k];
        }
      }
      let entry: number;
      if (size === 1) {
        this.places[items[from]] = at * WIDTH + lane;
        entry = -2 - items[from];
      } else {
        entry = this.build(boxes, items, from, from + size);
      }
      this.lanes[at * WIDTH + lane] = entry;
      for (let k = 0; k < 3; k++) {
        this.min[at * 12 + k * 4 + lane] = down(low[k] - this.origin[k]);
        this.max[at * 12 + k * 4 + lane] = up(high[k] - this.origin[k]);
      }
      from += size;
    }
    return at;
  }
}

/** How many of `count` items, more than `WIDTH`, go in the first part when they are halved. */
function firstHalf(count: number): number {
  return Math.min(Math.ceil(Math.ceil(count / WIDTH) / 2) * WIDTH, count);
}

/**
 * The sizes of the groups, in order, that `build` splits `count` items into, one per lane: as
 * golf_bvh's `groups`. `split` is called with each range that is halved and its first part's size.
 */
function groups(
  count: number,
  split: (from: number, to: number, first: number) => void,
): { sizes: number[]; count: number } {
  const sizes = [0, 0, 0, 0];
  if (count <= WIDTH) {
    for (let i = 0; i < count; i++) sizes[i] = 1;
    return { sizes, count };
  }
  const halves: number[] = [];
  const half = firstHalf(count);
  split(0, count, half);
  let start = 0;
  for (const part of [half, count - half]) {
    if (part <= WIDTH) {
      halves.push(part);
    } else {
      const first = firstHalf(part);
      split(start, start + part, first);
      halves.push(first, part - first);
    }
    start += part;
  }
  // A small group is spread over the lanes left spare, its items each taking one.
  let spare = WIDTH - halves.length;
  let used = 0;
  for (const size of halves) {
    if (size - 1 <= spare) {
      for (let i = 0; i < size; i++) sizes[used + i] = 1;
      used += size;
      spare -= size - 1;
    } else {
      sizes[used] = size;
      used += 1;
    }
  }
  return { sizes, count: used };
}

/** How many nodes `build` makes over `count` items. */
function nodeCount(count: number): number {
  if (count === 0) return 0;
  const { sizes, count: used } = groups(count, () => {});
  let n = 1;
  for (let i = 0; i < used; i++) if (sizes[i] > 1) n += nodeCount(sizes[i]);
  return n;
}

/**
 * Orders `items[from..to]` so that those before `at` have the lowest centres along the axis their
 * centres spread furthest.
 */
function halve(boxes: Boxes, items: Uint32Array, from: number, to: number, at: number): void {
  const low = [Infinity, Infinity, Infinity];
  const high = [-Infinity, -Infinity, -Infinity];
  for (let i = from; i < to; i++) {
    for (let k = 0; k < 3; k++) {
      const c = boxes[items[i] * 6 + k] + boxes[items[i] * 6 + 3 + k];
      if (c < low[k]) low[k] = c;
      if (c > high[k]) high[k] = c;
    }
  }
  let axis = 0;
  for (let k = 1; k < 3; k++) if (high[k] - low[k] > high[axis] - low[axis]) axis = k;
  if (at >= to) return;
  const key = (item: number) => {
    const c = boxes[item * 6 + axis] + boxes[item * 6 + 3 + axis];
    return Number.isNaN(c) ? Infinity : c;
  };
  // Quickselect: the item at `at` is where it would be in order, smaller ones before it.
  let lo = from;
  let hi = to - 1;
  while (hi > lo) {
    const pivot = key(items[(lo + hi) >>> 1]);
    let i = lo;
    let j = hi;
    while (i <= j) {
      while (key(items[i]) < pivot) i++;
      while (key(items[j]) > pivot) j--;
      if (i <= j) {
        const t = items[i];
        items[i] = items[j];
        items[j] = t;
        i++;
        j--;
      }
    }
    if (at <= j) hi = j;
    else if (at >= i) lo = i;
    else return;
  }
}
