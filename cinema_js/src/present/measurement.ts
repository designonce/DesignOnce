// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { InspectMeasurement, InspectReport } from '../kernel/inspect.ts';
import type { Presentation } from './present.ts';

/** Choose a native value from the reports for one face or two faces, in report order. */
export function selectMeasurement(
  report: InspectReport,
  surfaces: 1 | 2,
  field?: string,
): InspectMeasurement & { value: number } {
  const entries = surfaces === 1 ? report.items : report.pairs;
  for (const entry of entries) {
    for (const measurement of entry.measurements) {
      const name = measurement.field.charAt(0).toLowerCase() + measurement.field.slice(1);
      if (
        (field === undefined || field === name) &&
        typeof measurement.value === 'number' &&
        Number.isFinite(measurement.value) &&
        measurement.unit.trim() !== ''
      ) {
        return measurement as InspectMeasurement & { value: number };
      }
    }
  }
  throw new Error(`Measurement ${field ?? 'value'} is unavailable for the selected surfaces`);
}

/** Format a native measurement with at least two decimals and three significant figures. */
export function formatMeasurementValue(value: number): string {
  if (!Number.isFinite(value)) throw new Error('Measurement value must be finite');
  if (value === 0) return '0.00';
  return value.toFixed(Math.min(12, Math.max(2, 2 - Math.floor(Math.log10(Math.abs(value))))));
}

/** Convert a kernel field name to a readable label. */
export function measurementLabel(field: string): string {
  return field
    .replace(/([A-Z])/g, ' $1')
    .replace(/^./, (c) => c.toUpperCase())
    .trim();
}

/** Whether a presentation explicitly requests a view rather than only a saved version. */
export function hasPresentationView(p: Presentation): boolean {
  return Boolean(
    p.parts?.length ||
      p.faces?.length ||
      p.view ||
      p.sections?.some((section) => !('remove' in section)) ||
      p.feature_section ||
      p.annotation ||
      p.compare_version != null ||
      p.measurement?.surfaces?.length,
  );
}
