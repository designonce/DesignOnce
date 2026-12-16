// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { look } from '../core/look.ts';
import type { Instance, Model, Node, Selection } from './model.ts';
import type { SectionCap } from './section.ts';

export const GROUP_COLOURS = ['orange', 'green', 'blue'] as const;
export type GroupColour = (typeof GROUP_COLOURS)[number];
export type SelectedObject = Model | Node | Instance | Selection | SectionCap;
export interface SelectionGroup {
  readonly colour: GroupColour;
  readonly selection: readonly SelectedObject[];
}
export interface SelectOptions {
  group?: GroupColour;
  add?: boolean;
}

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

/** The lighter default group colour for a selection, before any custom highlight colour. */
export function selectedHex(colour: GroupColour): string {
  return lighterHex(groupHex(colour));
}

/** A `#rrggbb` colour a third of the way to white. */
export function lighterHex(hex: string): string {
  const lighter = [1, 3, 5].map((i) => {
    const v = Number.parseInt(hex.slice(i, i + 2), 16);
    return Math.round(v + (255 - v) * 0.35)
      .toString(16)
      .padStart(2, '0');
  });
  return `#${lighter.join('')}`;
}
