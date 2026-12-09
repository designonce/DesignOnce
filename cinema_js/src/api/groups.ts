// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { look } from '../core/look.ts';

export const GROUP_COLOURS = ['orange', 'green', 'blue'] as const;
export type GroupColour = (typeof GROUP_COLOURS)[number];

/** The three selection colours have the same HSL lightness. */
export function groupHex(colour: GroupColour): string {
  switch (colour) {
    case 'orange':
      return look.highlight;
    case 'green':
      return '#00ff80';
    case 'blue':
      return '#0080ff';
  }
}
