// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the system-recording components share: their styles, number formatting, unit
// conversion, and following a playback's time.

import { readSystemRecording, type SystemPlayback, type SystemRecording } from './system.ts';
import { SERIES_COUNT, SYSTEM_THEME_STYLE } from './system-theme.ts';

/** A playback to follow, or a recording to show without a clock. */
export type SystemSource = SystemPlayback | SystemRecording;

/** A component's view of its source. Without a playback, `time` is null and `seek` does nothing. */
export type SystemClock = {
  recording: SystemRecording;
  playback: SystemPlayback | null;
  time(): number | null;
  seek(seconds: number): void;
  subscribe(listener: () => void): () => void;
};

export function systemClock(source: SystemSource): SystemClock {
  if ('onChange' in source && typeof source.onChange === 'function') {
    const playback = source as SystemPlayback;
    return {
      recording: playback.recording,
      playback,
      time: () => playback.currentTime,
      seek: (seconds) => {
        playback.pause();
        playback.seek(seconds);
      },
      subscribe: (listener) => playback.onChange(listener),
    };
  }
  const recording = readSystemRecording(source);
  return {
    recording,
    playback: null,
    time: () => null,
    seek: () => {},
    subscribe: () => () => {},
  };
}

/** `light` or `dark`, or `auto` to follow the page. */
export type SystemTheme = 'light' | 'dark' | 'auto';

/** The element above `element`, across shadow roots. */
function above(element: Element): Element | null {
  if (element.parentElement) return element.parentElement;
  const root = element.getRootNode();
  return root instanceof ShadowRoot ? root.host : null;
}

/** sRGB luminance of a computed `rgb()`/`rgba()` colour, or null if it is transparent or unknown. */
function luminance(colour: string): number | null {
  const parts = colour.match(/[\d.]+/g)?.map(Number);
  if (!parts || parts.length < 3 || (parts.length > 3 && parts[3] < 0.5)) return null;
  const [r, g, b] = parts.map((c) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/**
 * The theme for `auto` at `element`: the page's `color-scheme` if it names one, else whether
 * the nearest opaque background is dark, else the system's colour scheme.
 */
export function pageTheme(element: Element): 'light' | 'dark' {
  if (typeof getComputedStyle === 'function') {
    const scheme = getComputedStyle(element).colorScheme;
    if (scheme === 'light' || scheme === 'dark') return scheme;
    for (let at: Element | null = element; at; at = above(at)) {
      const light = luminance(getComputedStyle(at).backgroundColor);
      if (light !== null) return light < 0.2 ? 'dark' : 'light';
    }
  }
  return globalThis.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

/**
 * A component's theme: `set` changes the option and calls back even when the theme stays the
 * same; `stop` stops following the page.
 */
export type SystemThemeFollower = { set(theme: SystemTheme): void; stop(): void };

/** Attributes whose change on the host's ancestors may change the page's theme. */
const THEME_ATTRIBUTES = ['class', 'style', 'data-theme', 'data-color-scheme'];

/**
 * Sets `host`'s `data-theme` (and so its `color-scheme`) from `theme`, then calls `changed`
 * whenever the result changes. For `auto` it follows the page: it checks again when the system's
 * colour scheme changes, or when the `class`, `style`, `data-theme` or `data-color-scheme`
 * attribute of an element above the host changes.
 */
export function followTheme(
  host: HTMLElement,
  theme: SystemTheme = 'auto',
  changed: () => void = () => {},
): SystemThemeFollower {
  let option = theme;
  const apply = () => {
    const name = option === 'auto' ? pageTheme(above(host) ?? host) : option;
    if (host.dataset.theme === name) return;
    host.dataset.theme = name;
    changed();
  };
  const media = globalThis.matchMedia?.('(prefers-color-scheme: dark)');
  media?.addEventListener('change', apply);
  const observer =
    typeof MutationObserver === 'undefined' ? undefined : new MutationObserver(() => apply());
  const watch = () => {
    observer?.disconnect();
    if (option !== 'auto') return;
    for (let at = above(host); at; at = above(at))
      observer?.observe(at, { attributes: true, attributeFilter: THEME_ATTRIBUTES });
  };
  apply();
  watch();
  return {
    set(next) {
      option = next;
      const before = host.dataset.theme;
      apply();
      // Also with the same theme, so that a page can ask for colours to be resolved again.
      if (host.dataset.theme === before) changed();
      watch();
    },
    stop() {
      media?.removeEventListener('change', apply);
      observer?.disconnect();
    },
  };
}

/** Turns CSS colours into colours a canvas can use, as computed inside a component. */
export type SystemColours = {
  /**
   * The computed colour of `css`: any CSS colour, including `var(--x)` and `light-dark(a, b)`,
   * which follows the component's `color-scheme`. Text that is not a colour gives `fallback`
   * (else the text itself). Results are kept until `clear`.
   */
  resolve(css: string, fallback?: string): string;
  /** Forgets the results, after a theme change. */
  clear(): void;
};

/**
 * A colour resolver for a component: a hidden element in `root` takes each colour as its CSS
 * `color`, and its computed `color` is the result.
 */
export function systemColours(root: ShadowRoot | HTMLElement): SystemColours {
  const cache = new Map<string, string>();
  let probe: HTMLElement | null = null;
  return {
    resolve(css, fallback) {
      const known = cache.get(css);
      if (known !== undefined) return known;
      if (typeof getComputedStyle !== 'function' || typeof document === 'undefined')
        return fallback ?? css;
      if (!probe?.isConnected) {
        probe = document.createElement('span');
        probe.setAttribute('aria-hidden', 'true');
        probe.style.cssText =
          'position:absolute;width:0;height:0;overflow:hidden;visibility:hidden';
        root.append(probe);
      }
      probe.style.color = '';
      probe.style.color = css;
      const value = probe.style.color ? getComputedStyle(probe).color : '';
      const result = value || fallback || css;
      cache.set(css, result);
      return result;
    },
    clear() {
      cache.clear();
    },
  };
}

/**
 * Layout and colours. Colours are the theme's custom properties (`SYSTEM_THEME_STYLE`); a page
 * can set `--system-<name>` on the container to change one.
 */
export const SYSTEM_STYLE = `${SYSTEM_THEME_STYLE}
  :host { display:block; color:var(--fg); font:13px system-ui; min-width:0; }
  * { box-sizing:border-box; }
  .frame { background:var(--bg); border:1px solid var(--line); border-radius:10px; overflow:hidden; min-width:0; }
  .head { display:flex; align-items:center; flex-wrap:wrap; gap:6px 10px; padding:8px 10px; border-bottom:1px solid var(--line); }
  .head h2 { font-size:14px; margin:0; font-weight:600; }
  .grow { flex:1; }
  button, select, input { font:inherit; color:inherit; background:transparent; border:1px solid var(--control);
    border-radius:5px; padding:4px 9px; cursor:pointer; }
  input[type=search], input[type=text] { cursor:text; min-width:0; }
  button:hover { background:var(--hover); }
  button:focus-visible, select:focus-visible, input:focus-visible, [tabindex]:focus-visible { outline:2px solid var(--accent); }
  button[aria-pressed=true] { background:var(--accent-soft); border-color:var(--accent); }
  .muted { color:var(--muted); font-size:12px; }
  .scroll { overflow:auto; max-width:100%; }
  table { border-collapse:collapse; width:100%; }
  th, td { padding:6px 8px; border-bottom:1px solid var(--line); text-align:left; vertical-align:top; }
  th { font-weight:500; color:var(--muted); position:sticky; top:0; background:var(--bg); }
  td.num { font-variant-numeric:tabular-nums; white-space:nowrap; text-align:right; }
  output, .num { font-variant-numeric:tabular-nums; }
  .pass { color:var(--pass); } .fail { color:var(--fail); } .partial { color:var(--muted); }
`;

/** The CSS colour of series `i` in a scope, from the theme. */
export function seriesColour(i: number): string {
  return `var(--series-${(i % SERIES_COUNT) + 1})`;
}

/** A value with four significant digits and its unit. */
export function formatValue(value: number | null | undefined, unit = ''): string {
  if (value == null || !Number.isFinite(value)) return '–';
  const magnitude = Math.abs(value);
  const number =
    magnitude !== 0 && (magnitude >= 1e5 || magnitude < 1e-3)
      ? value.toExponential(3)
      : String(Number(value.toPrecision(4)));
  return unit && unit !== '1' ? `${number} ${unit}` : number;
}

export function formatTime(seconds: number): string {
  return `${seconds.toFixed(3)} s`;
}

// SI dimensions over m, kg, s, A, K. Scope axes also distinguish angle from ratios.
type Unit = [number[], number];
const UNIT_SYMBOLS: Record<string, Unit> = {
  '1': [[0, 0, 0, 0, 0], 1],
  '%': [[0, 0, 0, 0, 0], 0.01],
  m: [[1, 0, 0, 0, 0], 1],
  mm: [[1, 0, 0, 0, 0], 1e-3],
  cm: [[1, 0, 0, 0, 0], 1e-2],
  µm: [[1, 0, 0, 0, 0], 1e-6],
  km: [[1, 0, 0, 0, 0], 1e3],
  s: [[0, 0, 1, 0, 0], 1],
  ms: [[0, 0, 1, 0, 0], 1e-3],
  µs: [[0, 0, 1, 0, 0], 1e-6],
  min: [[0, 0, 1, 0, 0], 60],
  h: [[0, 0, 1, 0, 0], 3600],
  kg: [[0, 1, 0, 0, 0], 1],
  g: [[0, 1, 0, 0, 0], 1e-3],
  N: [[1, 1, -2, 0, 0], 1],
  kN: [[1, 1, -2, 0, 0], 1e3],
  mN: [[1, 1, -2, 0, 0], 1e-3],
  J: [[2, 1, -2, 0, 0], 1],
  kJ: [[2, 1, -2, 0, 0], 1e3],
  Wh: [[2, 1, -2, 0, 0], 3600],
  W: [[2, 1, -3, 0, 0], 1],
  kW: [[2, 1, -3, 0, 0], 1e3],
  Pa: [[-1, 1, -2, 0, 0], 1],
  kPa: [[-1, 1, -2, 0, 0], 1e3],
  MPa: [[-1, 1, -2, 0, 0], 1e6],
  bar: [[-1, 1, -2, 0, 0], 1e5],
  V: [[2, 1, -3, -1, 0], 1],
  mV: [[2, 1, -3, -1, 0], 1e-3],
  kV: [[2, 1, -3, -1, 0], 1e3],
  A: [[0, 0, 0, 1, 0], 1],
  mA: [[0, 0, 0, 1, 0], 1e-3],
  Ω: [[2, 1, -3, -2, 0], 1],
  S: [[-2, -1, 3, 2, 0], 1],
  F: [[-2, -1, 4, 2, 0], 1],
  µF: [[-2, -1, 4, 2, 0], 1e-6],
  H: [[2, 1, -2, -2, 0], 1],
  mH: [[2, 1, -2, -2, 0], 1e-3],
  K: [[0, 0, 0, 0, 1], 1],
  rad: [[0, 0, 0, 0, 0], 1],
  deg: [[0, 0, 0, 0, 0], Math.PI / 180],
  rev: [[0, 0, 0, 0, 0], 2 * Math.PI],
  rpm: [[0, 0, -1, 0, 0], (2 * Math.PI) / 60],
  Hz: [[0, 0, -1, 0, 0], 1],
  kHz: [[0, 0, -1, 0, 0], 1e3],
};
const UNIT_ALIASES: Record<string, string> = {
  um: 'µm',
  μm: 'µm',
  us: 'µs',
  μs: 'µs',
  uF: 'µF',
  μF: 'µF',
  ohm: 'Ω',
  '°': 'deg',
};
const SUPERSCRIPTS: Record<string, string> = {
  '⁻¹': '-1',
  '⁻²': '-2',
  '⁻³': '-3',
  '¹': '1',
  '²': '2',
  '³': '3',
  '⁴': '4',
};

function parseUnit(text: string): [string, number] | null {
  const dimensions = [0, 0, 0, 0, 0, 0];
  let torqueForce = false;
  let factorCount = 0;
  let scale = 1;
  const parts = (text.trim().replace(/^Nm$/, 'N·m') || '1').split('/');
  for (const [i, part] of parts.entries()) {
    const factors = part.split(/[·* ⋅]+/).filter(Boolean);
    if (!factors.length) return null;
    for (const factor of factors) {
      const normal = factor.replace(/(⁻[¹²³]|[¹²³⁴])$/, (p) => `^${SUPERSCRIPTS[p]}`);
      const match = /^([^^]+)(?:\^([+-]?\d+|\([+-]?\d+\)))?$/.exec(normal);
      if (!match) return null;
      const symbol = UNIT_ALIASES[match[1]] ?? match[1];
      if (!Object.hasOwn(UNIT_SYMBOLS, symbol)) return null;
      const [dim, unitScale] = UNIT_SYMBOLS[symbol];
      const power = Number((match[2] ?? '1').replace(/[()]/g, '')) * (i === 0 ? 1 : -1);
      if (!Number.isSafeInteger(power)) return null;
      dim.forEach((d, j) => {
        dimensions[j] += d * power;
      });
      if (['rad', 'deg', 'rev', 'rpm'].includes(symbol)) dimensions[5] += power;
      factorCount++;
      if (power === 1 && ['N', 'kN', 'mN'].includes(symbol)) torqueForce = true;
      scale *= unitScale ** power;
      if (!Number.isFinite(scale) || scale <= 0) return null;
    }
  }
  const key = dimensions.join(',');
  // Force × length denotes torque, which has the same SI dimensions as energy.
  const kind =
    key === '2,1,-2,0,0,0' && parts.length === 1 && factorCount === 2 && torqueForce
      ? 'torque'
      : key;
  return [kind, scale];
}

/** Units of one kind convert into each other; unknown units group by their exact spelling. */
export function unitKind(unit: string): string {
  const parsed = parseUnit(unit);
  return parsed ? parsed[0] : `unit:${unit}`;
}

/**
 * The factor that turns a value in `from` into `to`, or null if the units differ in kind or are
 * unknown. Equal units give 1.
 */
export function unitFactor(from: string, to: string): number | null {
  if (from === to) return 1;
  const a = parseUnit(from);
  const b = parseUnit(to);
  if (!a || !b || a[0] !== b[0]) return null;
  const factor = a[1] / b[1];
  return Number.isFinite(factor) && factor > 0 ? factor : null;
}

/** The last component of a dotted id, or the whole id. */
export function shortName(id: string, prefix: string | null): string {
  return prefix && id.startsWith(`${prefix}.`) ? id.slice(prefix.length + 1) : id;
}

/** A shadow-rooted section with the shared styles plus `css`. */
export function shadowHost(css: string): { element: HTMLElement; root: ShadowRoot } {
  const element = document.createElement('section');
  element.dataset.theme = 'light';
  const root = element.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = SYSTEM_STYLE + css;
  root.append(style);
  return { element, root };
}

/** Makes an element with text, appended to `parent`. */
export function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  parent: Node,
  text = '',
  className = '',
): HTMLElementTagNameMap[K] {
  const child = document.createElement(tag);
  if (text) child.textContent = text;
  if (className) child.className = className;
  parent.appendChild(child);
  return child;
}

export function button(text: string, parent: Node, action: () => void): HTMLButtonElement {
  const result = make('button', parent, text);
  result.type = 'button';
  result.onclick = action;
  return result;
}
