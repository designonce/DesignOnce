// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { schemeAction } from '../core/navigation.ts';
import type { SchemeName } from '../core/options.ts';
import { COPY_KEY, REFERENCE_KEYS, SELECTION_KEYS } from '../core/placement-keys.ts';

export type HintOptions = { keys: string; text: string; highlight?: boolean };
export type Hint = { set(options: Partial<HintOptions>): void; remove(): void };

const actions: Record<string, string> = {
  orbit: 'Orbit',
  pan: 'Pan',
  roll: 'Roll',
  constrained: 'Orbit',
  zoom: 'Zoom',
};

/** Shows the current controls without intercepting input. */
export class ControlsHint {
  readonly element = document.createElement('div');
  private readonly extra = new Map<Hint, HintOptions>();
  private scheme: SchemeName = 'select';
  private referenceOn = false;
  private measureOn = false;
  private selectOnClick = true;
  private boxDrag = false;
  constructor(parent: HTMLElement) {
    this.element.className = 'golf-controls-hint';
    this.element.style.cssText =
      'position:absolute;bottom:12px;left:12px;pointer-events:none;color:var(--golf-text);font:11px/1.4 var(--golf-font-display);z-index:2;text-align:left;display:flex;flex-direction:column;gap:2px';
    parent.append(this.element);
  }
  add(options: HintOptions): Hint {
    const hint: Hint = {
      set: (next) => {
        const old = this.extra.get(hint);
        if (!old) return;
        this.extra.set(hint, { ...old, ...next });
        this.render();
      },
      remove: () => {
        this.extra.delete(hint);
        this.render();
      },
    };
    this.extra.set(hint, { ...options });
    this.render();
    return hint;
  }
  update(scheme: SchemeName, referenceOn: boolean, selectOnClick = true, measureOn = false): void {
    this.scheme = scheme;
    this.referenceOn = referenceOn;
    this.selectOnClick = selectOnClick;
    this.measureOn = measureOn;
    this.render();
  }
  /** Shows the box selection keys in place of the list while a selection box is drawn. */
  setBoxDrag(on: boolean): void {
    if (on === this.boxDrag) return;
    this.boxDrag = on;
    this.render();
  }
  private render(): void {
    const rows: HintOptions[] = [];
    const ctrl = COPY_KEY === 'Cmd' ? COPY_KEY : 'Ctrl';
    if (this.boxDrag && !this.measureOn && !this.referenceOn) {
      this.show([
        { keys: SELECTION_KEYS.add, text: 'Add to selection' },
        { keys: ctrl === 'Cmd' ? ctrl : SELECTION_KEYS.inclusive, text: 'Inclusive select' },
        { keys: SELECTION_KEYS.xray, text: 'X-ray select' },
      ]);
      return;
    }
    if (this.measureOn) {
      rows.push(
        { keys: 'Click', text: 'Measure face' },
        { keys: 'Click again', text: 'Compare two faces' },
        { keys: 'Drag', text: 'Orbit' },
        { keys: 'Esc', text: 'Exit measure tool' },
      );
    } else if (this.referenceOn) {
      rows.push(
        { keys: 'Click', text: 'Place point' },
        { keys: `${REFERENCE_KEYS.chain} + Click`, text: 'Chain points' },
        { keys: ctrl === 'Cmd' ? ctrl : REFERENCE_KEYS.snap, text: 'Snap to edge' },
        { keys: REFERENCE_KEYS.datum, text: 'Place surface normal datum' },
        { keys: `${REFERENCE_KEYS.datum} + ${REFERENCE_KEYS.chain}`, text: 'Place plane datum' },
      );
    } else if (this.scheme === 'select' && this.selectOnClick) {
      rows.push(
        { keys: 'Click', text: 'Select face' },
        { keys: 'Click + drag', text: 'Multi-select' },
        { keys: `${SELECTION_KEYS.add} + Click`, text: 'Modify selection' },
      );
    }
    // Query the scheme table for every supported button/shift combination. Do not describe
    // gestures that the active scheme does not bind.
    for (const [name, button] of [
      ['Left', 1],
      ['Middle', 4],
      ['Right', 2],
      ['Left + Middle', 5],
      ['Right + Middle', 6],
    ] as const) {
      for (const modifiers of [
        { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, prefix: '' },
        { shiftKey: true, ctrlKey: false, altKey: false, metaKey: false, prefix: 'Shift + ' },
        { shiftKey: false, ctrlKey: true, altKey: false, metaKey: false, prefix: 'Ctrl + ' },
        { shiftKey: false, ctrlKey: false, altKey: true, metaKey: false, prefix: 'Alt + ' },
      ]) {
        const action = schemeAction(this.scheme, button, modifiers);
        const plain = schemeAction(this.scheme, button, {
          shiftKey: false,
          ctrlKey: false,
          altKey: false,
          metaKey: false,
        });
        if (action && (!modifiers.prefix || action !== plain))
          rows.push({ keys: `${modifiers.prefix}${name} drag`, text: actions[action] });
      }
    }
    rows.push(...this.extra.values());
    this.show(rows);
  }
  private show(rows: HintOptions[]): void {
    this.element.replaceChildren(
      ...rows.map(({ keys, text, highlight }) => {
        const row = document.createElement('div');
        row.textContent = `${keys}: ${text}`;
        row.style.color = highlight ? 'var(--golf-primary, #d35436)' : '';
        row.style.opacity = highlight ? '1' : '0.7';
        return row;
      }),
    );
    this.element.parentElement?.style.setProperty(
      '--golf-hint-height',
      `${this.element.offsetHeight}px`,
    );
  }
  dispose(): void {
    this.element.parentElement?.style.removeProperty('--golf-hint-height');
    this.element.remove();
  }
}
