// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from './errors.ts';

/** A point or direction as plain data, as functions accept it. */
export type Vec3Input =
  | Vec3
  | readonly [number, number, number]
  | { readonly x: number; readonly y: number; readonly z: number };

const AXES: Record<string, number> = { x: 0, y: 1, z: 2 };

/**
 * A point or direction: an array of three numbers that also has `x`, `y` and `z`, as Three.js's
 * `Vector3` does. A write through any of these calls `onChange`, so a `Vec3` that belongs to an
 * object changes the object.
 */
export class Vec3 extends Array<number> {
  /** Called after each write. */
  onChange: (() => void) | null = null;
  declare x: number;
  declare y: number;
  declare z: number;

  static override get [Symbol.species]() {
    return Array;
  }

  constructor(x = 0, y = 0, z = 0) {
    super(3);
    this[0] = x;
    this[1] = y;
    this[2] = z;
    // biome-ignore lint/correctness/noConstructorReturn: a proxy is the only way to see writes by index, such as `v[0] = 1`.
    return new Proxy(this, {
      get(target, key, receiver) {
        if (typeof key === 'string' && key in AXES) {
          return target[AXES[key]];
        }
        return Reflect.get(target, key, receiver);
      },
      set(target, key, value, receiver) {
        const index = typeof key === 'string' && key in AXES ? AXES[key] : Number(key);
        if (index === 0 || index === 1 || index === 2) {
          target[index] = value;
          target.onChange?.();
          return true;
        }
        return Reflect.set(target, key, value, receiver);
      },
    });
  }

  /** Sets all three values, calling `onChange` once. */
  set(x: number, y: number, z: number): this {
    const listener = this.onChange;
    this.onChange = null;
    this[0] = x;
    this[1] = y;
    this[2] = z;
    this.onChange = listener;
    listener?.();
    return this;
  }

  /** Sets the values from another point or direction. */
  copy(v: Vec3Input): this {
    const [x, y, z] = values(v);
    return this.set(x, y, z);
  }

  /** The values as a plain array. */
  toArray(): [number, number, number] {
    return [this[0], this[1], this[2]];
  }
}

function values(v: Vec3Input): [number, number, number] {
  if ('x' in v && !Array.isArray(v)) {
    return [v.x, v.y, v.z];
  }
  const a = v as readonly number[];
  return [a[0], a[1], a[2]];
}

/** A new `Vec3` from any accepted input. Values that are not finite are an `InvalidValue`. */
export function toVec3(input: Vec3Input, where: string): Vec3 {
  const [x, y, z] = values(input);
  if (![x, y, z].every(Number.isFinite)) {
    throw invalid(where, 'needs three finite numbers');
  }
  return new Vec3(x, y, z);
}

/** The dot product of two three-number arrays. */
export function dot(a: ArrayLike<number>, b: ArrayLike<number>): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

/** The cross product of two three-number arrays. */
export function cross(a: ArrayLike<number>, b: ArrayLike<number>): [number, number, number] {
  return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}

/** A three-number array scaled to length 1; a zero array stays zero. */
export function normalize(v: ArrayLike<number>): [number, number, number] {
  const length = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / length, v[1] / length, v[2] / length];
}
