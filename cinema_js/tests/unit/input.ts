// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Key and wheel input with every field the canvas sends, for the tests. Modifiers default to none.

import type { KeyInput, Modifiers, WheelInput } from '../../src/core/input.ts';

export const noModifiers: Modifiers = {
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};

const namedCodes: Record<string, string> = {
  ' ': 'Space',
  '+': 'Equal',
  '=': 'Equal',
  '-': 'Minus',
  Shift: 'ShiftLeft',
  Control: 'ControlLeft',
  Alt: 'AltLeft',
  Meta: 'MetaLeft',
};

/** The `KeyboardEvent.code` a US keyboard gives with `key`. */
function codeOf(key: string): string {
  if (/^[a-z]$/i.test(key)) return `Key${key.toUpperCase()}`;
  if (/^[0-9]$/.test(key)) return `Digit${key}`;
  return namedCodes[key] ?? key;
}

export function keyInput(
  type: KeyInput['type'],
  key: string,
  options: Partial<Modifiers> & { repeat?: boolean } = {},
): KeyInput {
  return { type, key, code: codeOf(key), repeat: false, ...noModifiers, ...options };
}

const modifierFields: Record<string, keyof Modifiers> = {
  Shift: 'shiftKey',
  Control: 'ctrlKey',
  Alt: 'altKey',
  Meta: 'metaKey',
};

/**
 * A keyboard that remembers which modifier keys are down: each input it makes carries the
 * modifiers held after the key, as a browser's do.
 */
export function keyboard(): (type: KeyInput['type'], key: string) => KeyInput {
  const held = { ...noModifiers };
  return (type, key) => {
    const field = modifierFields[key];
    if (field) held[field] = type === 'keydown';
    return keyInput(type, key, held);
  };
}

export function wheelInput(
  x: number,
  y: number,
  deltaY: number,
  modifiers: Partial<Modifiers> = {},
): WheelInput {
  return { type: 'wheel', x, y, deltaY, ...noModifiers, ...modifiers };
}
