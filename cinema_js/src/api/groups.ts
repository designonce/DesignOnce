// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { look } from '../core/look.ts';
import type { Instance, Model, Node, Selection } from './model.ts';

export const GROUP_COLOURS = ['orange', 'green', 'blue'] as const;
export type GroupColour = (typeof GROUP_COLOURS)[number];
export type SelectedObject = Model | Node | Instance | Selection;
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
