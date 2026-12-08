// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A summary of what the viewer shows, for screen readers: the models and their parts, the sections
// and what is selected, as a region a screen reader finds by its label, hidden from sight. Notes
// are text in the page already. `viewer.summary` gives the same text.

export type SummaryInput = {
  models: Array<{ name: string; parts: string[] }>;
  sections: number;
  selected: string[];
};

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** The most names a sentence lists; the rest are counted. */
const MOST_NAMES = 8;

/**
 * The parts' names, each once, with how many times a name repeats, at most `MOST_NAMES` of them.
 * A name with a number after a dash (`Washer-2`) is a copy of the name before it when that name is
 * there too, as importers name the copies of a part.
 */
function named(names: string[]): string {
  const all = new Set(names);
  const counts = new Map<string, number>();
  for (const n of names) {
    const base = /^(.*)-\d+$/.exec(n)?.[1];
    const name = base !== undefined && all.has(base) ? base : n;
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  const listed = [...counts]
    .slice(0, MOST_NAMES)
    .map(([n, c]) => (c > 1 ? `${n} (${c} times)` : n));
  const rest = counts.size - listed.length;
  if (rest > 0) listed.push(`and ${plural(rest, 'other name')}`);
  return listed.join(', ');
}

/** The summary's sentences. */
export function summarise(input: SummaryInput): string[] {
  if (input.models.length === 0) return ['Shows no model.'];
  const out = [`Shows ${plural(input.models.length, 'model')}.`];
  for (const m of input.models) {
    out.push(
      m.parts.length === 0
        ? `${m.name}: no parts.`
        : `${m.name}: ${plural(m.parts.length, 'part')}, ${named(m.parts)}.`,
    );
  }
  if (input.sections > 0) out.push(`Cut by ${plural(input.sections, 'section')}.`);
  if (input.selected.length > 0) out.push(`Selected: ${named(input.selected)}.`);
  return out;
}

/** The hidden region the summary is written into. */
export class SummaryRegion {
  private readonly element: HTMLElement | null = null;

  constructor(host: HTMLElement) {
    if (typeof document === 'undefined' || typeof host.append !== 'function') return;
    const element = document.createElement('section');
    // A test's stand-in for the page may make elements that are not whole.
    if (typeof element.setAttribute !== 'function') return;
    element.className = 'golf-summary';
    element.setAttribute('aria-label', 'Model summary');
    element.style.cssText =
      'position:absolute;width:1px;height:1px;margin:-1px;padding:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap;border:0';
    host.append(element);
    this.element = element;
  }

  write(lines: string[]): void {
    if (!this.element || typeof this.element.replaceChildren !== 'function') return;
    this.element.replaceChildren(
      ...lines.map((line) => {
        const p = document.createElement('p');
        p.textContent = line;
        return p;
      }),
    );
  }

  dispose(): void {
    this.element?.remove?.();
  }
}
