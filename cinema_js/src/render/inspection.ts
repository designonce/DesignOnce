// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// golf's inspection report, as experiment-JS's measure tool reads it: the kernel writes it
// (`kernel/inspect.ts`), and these are the tool's own helpers for its fields.

export type {
  InspectItem,
  InspectMeasurement,
  InspectReport,
  InspectWitness,
} from '../kernel/inspect.ts';

export interface InspectionOptions {
  maximum?: boolean;
}

export const ANGLE_FIELDS = new Set(['Angle', 'IncludedAngle', 'AngularCoverage']);
export const COUNT_FIELDS = new Set([
  'VertexCount',
  'EdgeCount',
  'FaceCount',
  'ShellCount',
  'Inward',
]);
export function fieldPower(field: string): number {
  return ANGLE_FIELDS.has(field) || COUNT_FIELDS.has(field)
    ? 0
    : field === 'Area'
      ? 2
      : field === 'Volume' || field === 'SignedVolume'
        ? 3
        : 1;
}
