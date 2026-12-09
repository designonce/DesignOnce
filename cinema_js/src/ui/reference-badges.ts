// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { groupHex } from '../api/groups.ts';
import type { References } from '../api/references.ts';

/** A top-aligned list that keeps badges in place when their counts change. */
export class ReferenceBadges {
  readonly element = document.createElement('div');
  private readonly rows = new Map<string, HTMLElement>();
  private readonly stop: () => void;
  private readonly references: References;
  constructor(parent: HTMLElement, references: References) {
    this.references = references;
    this.element.className = 'golf-reference-badges';
    parent.append(this.element);
    this.stop = references.onChange(() => this.update());
    this.update();
  }
  update(): void {
    const badges = this.references.badges();
    const keys = new Set(badges.map(({ colour, kind }) => `${colour}:${kind}`));
    const old = new Map([...this.rows.keys()].map((key, index) => [key, index]));
    for (const [key, row] of this.rows)
      if (!keys.has(key)) {
        row.remove();
        this.rows.delete(key);
      }
    badges.forEach(({ colour, kind, count }, index) => {
      const plural = { point: 'points', line: 'lines', axis: 'axes', plane: 'planes' }[kind];
      const key = `${colour}:${kind}`;
      let row = this.rows.get(key);
      if (!row) {
        row = document.createElement('div');
        row.className = 'golf-reference-badge';
        row.append(document.createElement('span'));
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.textContent = '×';
        remove.className = 'golf-ui-button';
        remove.setAttribute('aria-label', `Remove ${colour} ${plural}`);
        remove.addEventListener('click', () => this.references.removeKind(colour, kind));
        row.append(remove);
        this.rows.set(key, row);
      }
      row.style.setProperty('--golf-reference-colour', groupHex(colour));
      (row.firstElementChild as HTMLElement).textContent = `${plural} ${count}`;
      this.element.append(row);
      const previous = old.get(key);
      if (previous !== undefined && previous > index) {
        row.style.transform = `translateY(${(previous - index) * 30}px)`;
        globalThis.requestAnimationFrame?.(() => {
          if (row) row.style.transform = 'translateY(0)';
        });
      } else row.style.transform = 'translateY(0)';
    });
  }
  dispose(): void {
    this.stop();
    this.element.remove();
  }
}
