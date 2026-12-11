// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Modifier state for canvas input. */
export type Modifiers = {
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
};

export type PointerInput = {
  [T in 'pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel']: Modifiers & {
    type: T;
    id: number;
    device: 'mouse' | 'pen' | 'touch';
    x: number;
    y: number;
    button: number;
    buttons: number;
  };
}['pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel'];

export type KeyInput =
  | (Modifiers & { type: 'keydown'; key: string; code: string; repeat: boolean })
  | (Modifiers & { type: 'keyup'; key: string; code: string; repeat: boolean });

export type WheelInput = Modifiers & { type: 'wheel'; x: number; y: number; deltaY: number };

export type InputEvent =
  | PointerInput
  | KeyInput
  | WheelInput
  | {
      type: 'touchpair';
      contacts: [{ id: number; x: number; y: number }, { id: number; x: number; y: number }];
    }
  | { type: 'blur' };
