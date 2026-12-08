// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { invalid } from './errors.ts';

/** A colour as functions accept it: CSS text, a number such as `0xdd3333`, or `{ r, g, b }`. */
export type ColorInput =
  | string
  | number
  | { readonly r: number; readonly g: number; readonly b: number };

const hex = (n: number) => `#${Math.round(n).toString(16).padStart(6, '0')}`;
const byte = (n: number) => Math.max(0, Math.min(255, Math.round(n)));

/**
 * The colour as `#rrggbb`. `names` maps CSS colour names to numbers (`CSS_COLORS`).
 */
export function parseColor(
  input: ColorInput,
  where: string,
  names: Readonly<Record<string, number>>,
): string {
  if (typeof input === 'number' && Number.isInteger(input) && input >= 0 && input <= 0xffffff) {
    return hex(input);
  }
  if (typeof input === 'object' && input !== null) {
    return hex((byte(input.r * 255) << 16) | (byte(input.g * 255) << 8) | byte(input.b * 255));
  }
  if (typeof input === 'string') {
    const text = input.trim().toLowerCase();
    const short = /^#([0-9a-f])([0-9a-f])([0-9a-f])$/.exec(text);
    if (short) {
      return `#${short[1]}${short[1]}${short[2]}${short[2]}${short[3]}${short[3]}`;
    }
    if (/^#[0-9a-f]{6}$/.test(text)) {
      return text;
    }
    const rgb = /^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(,\s*[\d.]+\s*)?\)$/.exec(text);
    if (rgb) {
      return hex((byte(+rgb[1]) << 16) | (byte(+rgb[2]) << 8) | byte(+rgb[3]));
    }
    if (text in names) {
      return hex(names[text]);
    }
  }
  throw invalid(where, `is not a colour: ${String(input)}`);
}
