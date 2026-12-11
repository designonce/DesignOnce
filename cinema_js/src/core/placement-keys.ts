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

/** Labels for the default selection and reference bindings. */
export const SELECTION_HINTS = [
  { keys: 'Click', text: 'Select face' },
  { keys: 'Click + drag', text: 'Multi-select' },
  { keys: `${SELECTION_KEYS.add} + Click`, text: 'Modify selection' },
] as const;
export const REFERENCE_HINTS = [
  { keys: 'Click', text: 'Place point' },
  { keys: `${REFERENCE_KEYS.chain} + Click`, text: 'Chain points' },
  { keys: COPY_KEY === 'Cmd' ? COPY_KEY : REFERENCE_KEYS.snap, text: 'Snap to edge' },
  { keys: REFERENCE_KEYS.datum, text: 'Place surface normal datum' },
  { keys: `${REFERENCE_KEYS.datum} + ${REFERENCE_KEYS.chain}`, text: 'Place plane datum' },
] as const;
