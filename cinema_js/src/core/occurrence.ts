// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** A saved part placement, scoped to its assembly root and every parent hop. */
export type OccurrenceRef = Readonly<{ root: string; path: readonly string[] }>;

/** Compares two portable occurrence references by value. */
export function sameOccurrence(a: OccurrenceRef, b: OccurrenceRef): boolean {
  return (
    a.root === b.root &&
    a.path.length === b.path.length &&
    a.path.every((id, index) => id === b.path[index])
  );
}
