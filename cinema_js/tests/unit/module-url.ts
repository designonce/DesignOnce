// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * A `data:` URL that imports `source`. Stack traces show `name` instead of the URL, which holds the
 * whole source.
 */
export function moduleUrl(source: string, name: string): string {
  return `data:text/javascript,${encodeURIComponent(`${source}\n//# sourceURL=${name}`)}`;
}
