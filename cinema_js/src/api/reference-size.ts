// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Box } from '../core/views.ts';

/** The length of reference axes and the side of reference planes. */
export function referenceSize(box: Box | null): number {
  return box ? Math.hypot(...box.max.map((value, i) => value - box.min[i])) / 4 : 1;
}
