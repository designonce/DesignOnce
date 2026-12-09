// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Default selection modifiers, also used by the controls hint. */
export const SELECTION_KEYS = { add: 'Shift', inclusive: 'Ctrl', xray: 'Alt' } as const;
/** Default reference placement modifiers, also used by the controls hint. */
export const REFERENCE_KEYS = { chain: 'Shift', snap: 'Ctrl', datum: 'Alt' } as const;
/** Platform's copy modifier (Meta acts as Control on macOS). */
export const COPY_KEY = /Mac|iPhone|iPad|iPod/.test(globalThis.navigator?.platform ?? '')
  ? 'Cmd'
  : 'Ctrl';
