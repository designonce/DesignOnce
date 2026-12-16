// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The scan `viewer.scan` plays (DESIGN.md §5.8): a band that sweeps across the view from left to
// right behind a line. In the band, a capture scan brightens the scanned surfaces and draws their
// edges black at twice their width; an inspect scan draws the scanned faces see-through and their
// edges over everything. The surfaces read the band from these uniforms (`style-texture.ts`), and
// which faces are scanned from each body's scan mask; the edges are drawn by meshes of their own
// (`edges.ts`).

/** The width of the band behind the line, as a share of the view's width. */
export const SCAN_TRAIL = 0.27;

/** How much of a face's opacity is left where an inspect scan's band is strongest. */
export const SCAN_OPACITY = 0.16;

/** What the scan's shaders read; one set per scene, shared by every body's materials. */
export type ScanUniforms = {
  /** Where the line is, as a share of the view's width from its left side. */
  scanPosition: { value: number };
  /** The width of the picture drawn, in device pixels. */
  scanWidth: { value: number };
  /** 0 when no scan runs, 1 for a capture scan, 2 for an inspect scan. */
  scanKind: { value: number };
};

export function scanUniforms(): ScanUniforms {
  return { scanPosition: { value: 0 }, scanWidth: { value: 1 }, scanKind: { value: 0 } };
}

/** The number `scanKind` holds for each kind of scan. */
export const SCAN_KIND = { capture: 1, inspect: 2 } as const;

/** Fragment shader declarations: the uniforms and `scanBand()`, 1 at the line, 0 outside the band. */
export const SCAN_FRAGMENT_PARS = `uniform float scanPosition;
uniform float scanWidth;
uniform float scanKind;
float scanBand() {
  float behind = scanPosition - gl_FragCoord.x / scanWidth;
  return step(0.0, behind) * (1.0 - smoothstep(0.0, ${SCAN_TRAIL.toFixed(2)}, behind));
}`;

/** The text a scan shows at the top centre of the view while it plays, by kind. */
export const SCAN_LABEL = {
  capture: 'Agent Viewing Geometry',
  inspect: 'Agent Inspecting Geometry',
} as const;

/**
 * The blue an inspect scan draws its edges and label in, in both themes. The live pages colour the
 * faces a query names in it too (`QUERY_COLOUR` in `examples/follow.js`).
 */
export const INSPECT_COLOR = '#2f74e0';

/** The colour a capture scan brightens its surfaces towards, which its label takes too: white. */
export const CAPTURE_COLOR = '#ffffff';

/** How a scan of `kind` is coloured in a theme: its edges in the band, its label and the label's halo. */
export type ScanLook = { edge: string; label: string; halo: string };

/**
 * The colours of a scan. A capture's label is white, the colour it brightens the scanned surfaces
 * towards; an inspect scan's label and edges are the inspect blue. A dark halo keeps light text
 * readable on a light view, and a light halo dark text on any view.
 */
export function scanLook(kind: keyof typeof SCAN_KIND, theme: 'light' | 'dark'): ScanLook {
  const dark = 'rgba(0, 0, 0, 0.85)';
  const light = 'rgba(255, 255, 255, 0.9)';
  if (kind === 'capture') return { edge: '#000000', label: CAPTURE_COLOR, halo: dark };
  return { edge: INSPECT_COLOR, label: INSPECT_COLOR, halo: theme === 'dark' ? dark : light };
}
