// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Box } from '../core/views.ts';
import type { Section, SectionPatch } from './section.ts';

/** The panel reads viewer state; the viewer owns section identity, focus and remembered settings. */
export type SectionUi = {
  state(): {
    section: Section | null;
    userOn: boolean;
    bounds: Box | null;
    pivot: readonly number[];
  };
  toggle(): boolean;
  edit(patch: SectionPatch, final: boolean): void;
};
