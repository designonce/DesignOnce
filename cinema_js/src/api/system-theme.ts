// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The light and dark colours of the system-recording components. The base colours are the
// viewer controls' (`ui/report-theme.ts`); each is a `--system-<name>` custom property a page can
// set to change it, with any CSS colour, `light-dark()` included.

export const SYSTEM_THEMES = {
  light: {
    bg: '#fffcf5',
    panel: '#f7f4ee',
    fg: '#16181c',
    muted: '#5e5e5f',
    line: '#dfddd8',
    control: '#808080',
    hover: '#eceae4',
    accent: '#1b1fe6',
    'accent-soft': '#e9eef7',
    wire: '#6b6f78',
    'wire-hover': '#16181c',
    value: '#2346c4',
    physical: '#2f7d32',
    group: '#8a5a00',
    pass: '#0b5c43',
    fail: '#b0213a',
    grid: 'rgb(22 24 28 / 12%)',
    event: 'rgb(22 24 28 / 24%)',
    cursor: '#16181c',
    limit: '#b8410a',
    'series-1': '#c2410c',
    'series-2': '#1d4ed8',
    'series-3': '#15803d',
    'series-4': '#7e22ce',
    'series-5': '#be123c',
    'series-6': '#8a6500',
  },
  dark: {
    bg: '#181a20',
    panel: '#111216',
    fg: '#f6f0e2',
    muted: '#b7b1a5',
    line: '#2b2f37',
    control: '#727783',
    hover: '#262a32',
    accent: '#8a91ff',
    'accent-soft': '#1f2231',
    wire: '#9aa0ab',
    'wire-hover': '#f6f0e2',
    value: '#7cc4ff',
    physical: '#6fcf73',
    group: '#f5c451',
    pass: '#49d8a3',
    fail: '#ff8a80',
    grid: 'rgb(246 240 226 / 12%)',
    event: 'rgb(246 240 226 / 26%)',
    cursor: '#f6f0e2',
    limit: '#f2914a',
    'series-1': '#f2914a',
    'series-2': '#66c8ff',
    'series-3': '#7ac74f',
    'series-4': '#c98bff',
    'series-5': '#ff6f6f',
    'series-6': '#e8d44d',
  },
} as const;

export type SystemThemeName = keyof typeof SYSTEM_THEMES;
export type SystemToken = keyof (typeof SYSTEM_THEMES)['light'];

/** How many series colours a theme has; series beyond take them again in order. */
export const SERIES_COUNT = 6;

/** The 3D trace colour for a viewer theme. */
export const SYSTEM_TRACE_COLOURS: Record<SystemThemeName, string> = {
  light: '#c2410c',
  dark: '#f2914a',
};

/** `light-dark(light, dark)` for a token: it follows the `color-scheme` where it is used. */
export const systemToken = (name: SystemToken) =>
  `light-dark(${SYSTEM_THEMES.light[name]}, ${SYSTEM_THEMES.dark[name]})`;

const tokens = Object.keys(SYSTEM_THEMES.light) as SystemToken[];

/**
 * The theme rules for a component's shadow root. `--<name>` resolves to the page's
 * `--system-<name>` if set, else to `light-dark()` of the light and dark colours. The host's
 * `data-theme` sets its `color-scheme`, which picks the side of every `light-dark()` inside, the
 * page's included: a page can set one `--system-<name>: light-dark(a, b)` for both themes.
 */
export const SYSTEM_THEME_STYLE = `
  :host { color-scheme:light; ${tokens.map((name) => `--_${name}:${systemToken(name)};`).join('')} }
  :host([data-theme=dark]) { color-scheme:dark; }
  :host { ${tokens.map((name) => `--${name}:var(--system-${name},var(--_${name}));`).join('')} }
`;
