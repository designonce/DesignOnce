// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { InputEvent } from '../../src/core/input.ts';

type Assert<T extends true> = T;
type IsNever<T> = [T] extends [never] ? true : false;
type KeyDown = Extract<InputEvent, { type: 'keydown' }>;
type PointerDown = Extract<InputEvent, { type: 'pointerdown' }>;
type KeyIsPresent = Assert<IsNever<KeyDown> extends false ? true : false>;
type PointerIsPresent = Assert<IsNever<PointerDown> extends false ? true : false>;
type CompleteKeys = Assert<
  KeyDown extends {
    code: string;
    repeat: boolean;
    shiftKey: boolean;
    ctrlKey: boolean;
    altKey: boolean;
    metaKey: boolean;
  }
    ? true
    : false
>;
export type InputAssertions = [KeyIsPresent, PointerIsPresent, CompleteKeys];
