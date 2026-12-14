// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { Section } from '../api/section.ts';
import type { SectionUi } from '../api/section-ui.ts';
import { boxCentre, SectionAngles, sectionRange } from '../core/section-controls.ts';
import { dot } from '../core/vec3.ts';

/** A section dialog never writes back while refreshing from section events. */
export class SectionPanel {
  readonly element = document.createElement('section');
  readonly header = document.createElement('div');
  private readonly title = document.createElement('strong');
  private readonly abort = new AbortController();
  private host?: SectionUi;
  private opened = false;
  private readonly angles = new WeakMap<Section, SectionAngles>();
  private readonly axes: HTMLButtonElement[] = [];
  private readonly sliders = new Map<
    string,
    { input: HTMLInputElement; value: HTMLOutputElement }
  >();
  private readonly checks = new Map<string, HTMLInputElement>();
  private readonly reset: HTMLButtonElement;
  onOpen: () => void = () => {};

  constructor(holder: HTMLElement) {
    this.element.className = 'golf-inspection golf-section-panel';
    this.element.setAttribute('role', 'dialog');
    this.element.setAttribute('aria-label', 'Section');
    this.header.className = 'golf-inspection-header';
    this.title.className = 'golf-inspection-title';
    const close = this.button('×', () => this.close());
    close.setAttribute('aria-label', 'Close section');
    this.header.append(this.title, close);
    const content = document.createElement('div');
    content.className = 'golf-inspection-content';
    const row = document.createElement('div');
    row.className = 'golf-section-axes';
    for (const [axis, name] of ['X', 'Y', 'Z'].entries()) {
      const button = this.button(name, () => {
        const angles = this.currentAngles();
        if (!angles) return;
        angles.choose(axis);
        this.rotate(true);
      });
      button.setAttribute('aria-label', `Section ${name} axis`);
      this.axes.push(button);
      row.append(button);
    }
    content.append(row);
    for (const name of ['Offset', 'Tilt', 'Turn']) {
      const label = document.createElement('label');
      label.className = 'golf-section-slider';
      const text = document.createElement('span');
      text.textContent = `${name}${name === 'Offset' ? ' (mm)' : ' (°)'}`;
      const value = document.createElement('output');
      const input = document.createElement('input');
      input.type = 'range';
      input.setAttribute('aria-label', `Section ${name.toLowerCase()}`);
      input.min = '0';
      input.max = name === 'Tilt' ? '180' : '360';
      input.step = 'any';
      for (const type of ['input', 'change'])
        input.addEventListener(
          type,
          () => {
            const state = this.host?.state();
            if (!state?.section) return;
            const number = Number(input.value);
            if (!Number.isFinite(number)) return;
            const final = type === 'change';
            if (name === 'Offset') {
              if (!state.bounds) return;
              const plane = state.section.plane;
              plane[3] = dot(plane, boxCentre(state.bounds)) + number;
              this.host?.edit({ plane }, final);
            } else {
              const angles = this.currentAngles();
              if (!angles) return;
              if (name === 'Tilt') angles.tilt = number;
              else angles.turn = number;
              this.rotate(final);
            }
          },
          { signal: this.abort.signal },
        );
      this.sliders.set(name, { input, value });
      label.append(text, value, input);
      content.append(label);
    }
    const checks = document.createElement('div');
    checks.className = 'golf-section-checks';
    for (const name of ['Flip', 'Ghost', 'Hatch']) {
      const label = document.createElement('label');
      const input = document.createElement('input');
      input.type = 'checkbox';
      input.setAttribute('aria-label', `Section ${name.toLowerCase()}`);
      const text = document.createElement('span');
      text.textContent = name;
      input.addEventListener(
        'change',
        () => {
          if (name === 'Flip') {
            const angles = this.currentAngles();
            if (!angles) return;
            angles.flip = input.checked;
            this.rotate(true);
          } else this.host?.edit({ [name.toLowerCase()]: input.checked }, true);
        },
        { signal: this.abort.signal },
      );
      this.checks.set(name, input);
      label.append(input, text);
      checks.append(label);
    }
    this.reset = this.button('Reset', () => {
      const state = this.host?.state();
      if (!state?.section || !state.bounds) return;
      this.currentAngles()?.choose(2);
      this.host?.edit(
        { plane: [0, 0, 1, boxCentre(state.bounds)[2]], ghost: false, hatch: true, show: true },
        true,
      );
    });
    content.append(checks, this.reset);
    this.element.append(this.header, content);
    holder.append(this.element);
    for (const type of ['pointerdown', 'pointerup', 'click', 'dblclick', 'wheel'])
      this.element.addEventListener(type, (event) => event.stopPropagation(), {
        signal: this.abort.signal,
      });
    this.element.addEventListener(
      'keydown',
      (event) => {
        if (
          event.key !== 'Escape' ||
          (event.target as HTMLElement).closest('input,textarea,select,[contenteditable=true]')
        )
          return;
        if (this.close()) {
          event.preventDefault();
          event.stopPropagation();
        }
      },
      { signal: this.abort.signal },
    );
    this.refresh();
  }

  connect(host: SectionUi): void {
    this.host = host;
    this.refresh();
  }

  private button(text: string, action: () => void): HTMLButtonElement {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'golf-ui-button';
    button.textContent = text;
    button.addEventListener('click', action, { signal: this.abort.signal });
    return button;
  }

  private currentAngles(): SectionAngles | undefined {
    const section = this.host?.state().section;
    if (!section) return;
    let angles = this.angles.get(section);
    if (!angles) {
      angles = new SectionAngles();
      angles.read(section.plane);
      this.angles.set(section, angles);
    }
    return angles;
  }

  private rotate(final: boolean): void {
    const state = this.host?.state();
    const angles = this.currentAngles();
    if (!state?.section || !angles) return;
    const normal = angles.normal();
    this.host?.edit({ plane: [...normal, dot(normal, state.pivot)] }, final);
  }

  refresh(open = false): void {
    const state = this.host?.state();
    const section = state?.section;
    if (!section) this.opened = false;
    else if (open && !this.opened) {
      this.opened = true;
      this.onOpen();
    }
    this.element.style.display = this.opened ? 'flex' : 'none';
    if (!section || !state) return;
    this.title.textContent = `Section · ${section.name ?? 'Unnamed'}`;
    const angles = this.currentAngles();
    if (!angles) return;
    angles.read(section.plane);
    this.axes.forEach((b, i) => {
      b.setAttribute('aria-pressed', String(i === angles.axis));
    });
    for (const [name, input] of this.checks)
      input.checked =
        name === 'Flip'
          ? angles.flip
          : name === 'Ghost'
            ? section.options.ghost
            : section.options.hatch;
    this.reset.disabled = !state.bounds;
    for (const [name, { input, value }] of this.sliders) {
      let number = name === 'Tilt' ? angles.tilt : angles.turn;
      if (name === 'Offset') {
        input.disabled = !state.bounds;
        const range = state.bounds
          ? sectionRange(section.plane, state.bounds)
          : { min: 0, max: 0, value: section.plane[3] };
        input.min = String(range.min);
        input.max = String(range.max);
        number = range.value;
      }
      input.value = String(number);
      value.textContent = String(number);
    }
  }

  close(): boolean {
    if (!this.opened) return false;
    this.opened = false;
    this.element.style.display = 'none';
    return true;
  }

  dispose(): void {
    this.abort.abort();
    this.element.remove();
  }
}
