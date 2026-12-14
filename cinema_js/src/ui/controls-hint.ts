// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { BindingContext, InputBinding } from '../core/binding-types.ts';
import { matchBinding } from '../core/bindings.ts';
import { defaultBindings } from '../core/schemes.ts';

export type HintOptions = { keys: string; text: string; highlight?: boolean };
export type Hint = { set(options: Partial<HintOptions>): void; remove(): void };

const actions: Record<string, string> = {
  orbit: 'Orbit',
  pan: 'Pan',
  roll: 'Roll',
  orbitConstrained: 'Orbit',
  zoomDrag: 'Zoom',
};

const buttonNames: Record<number, string> = {
  1: 'Left',
  2: 'Right',
  4: 'Middle',
  5: 'Left + Middle',
  6: 'Right + Middle',
};
const descriptions: Record<string, string> = {
  selectFace: 'Select face',
  selectBox: 'Select faces',
  placeReference: 'Place reference',
  measureFace: 'Measure face',
  copySelection: 'Copy selection',
  chain: 'Chain points',
  snap: 'Snap to edges',
  xraySelect: 'X-ray select',
  inclusiveSelect: 'Inclusive select',
  cancel: 'Cancel',
};

/** Describe commands actually installed in an eligible input context. */
export function describeBindings(
  bindings: readonly InputBinding[],
  context: BindingContext,
  platform: 'macos' | 'other' = 'other',
): readonly (HintOptions & { ariaLabel: string })[] {
  return bindings
    .filter(
      (binding) =>
        (binding.context ?? 'canvas') === context &&
        (binding.platform === undefined ||
          binding.platform === 'all' ||
          binding.platform === platform) &&
        binding.device !== 'pen',
    )
    .flatMap((binding) => {
      const command = binding.command;
      const text =
        command.action === 'setMode'
          ? descriptions[command.mode]
          : (descriptions[command.action] ?? actions[command.action]);
      if (!text || binding.phase === 'release' || command.action === 'copySelection') return []; // Page-owned copy hints appear only while content exists.
      const modifiers = Object.entries(binding.modifiers ?? {})
        .filter(([, on]) => on === true)
        .map(([name]) =>
          name === 'ctrl'
            ? 'Ctrl'
            : name === 'meta'
              ? platform === 'macos'
                ? 'Cmd'
                : 'Meta'
              : name.charAt(0).toUpperCase() + name.slice(1),
        );
      const input =
        binding.device === 'keyboard'
          ? ({ ' ': 'Space', Escape: 'Esc', Control: 'Ctrl', Meta: 'Cmd' }[binding.key ?? ''] ??
            binding.key ??
            '')
          : binding.device === 'wheel'
            ? 'Wheel'
            : (buttonNames[binding.buttons ?? 1] ?? 'Pointer');
      const suffix = binding.phase === 'drag' ? ' drag' : binding.phase === 'tap' ? ' click' : '';
      const keys =
        (binding.device === 'keyboard'
          ? [input, ...modifiers.filter((part) => part !== input)]
          : [...modifiers, input]
        ).join(' + ') + suffix;
      return [{ keys, text, ariaLabel: `${keys}: ${text}` }];
    });
}

/** Shows the current controls without intercepting input. */
export class ControlsHint {
  readonly element = document.createElement('div');
  private readonly extra = new Map<Hint, HintOptions>();
  private referenceOn = false;
  private measureOn = false;
  private selectOnClick = true;
  private boxDrag = false;
  private controlsOn = true;
  private platform: 'macos' | 'other' = /Mac/.test(globalThis.navigator?.platform ?? '')
    ? 'macos'
    : 'other';
  private cameraBindings: readonly InputBinding[] | null = null;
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
  update(
    referenceOn: boolean,
    selectOnClick = true,
    measureOn = false,
    controlsOn = true,
    platform: 'macos' | 'other' = this.platform,
    cameraBindings: readonly InputBinding[] | null = null,
  ): void {
    this.referenceOn = referenceOn;
    this.selectOnClick = selectOnClick;
    this.measureOn = measureOn;
    this.controlsOn = controlsOn;
    this.platform = platform;
    this.cameraBindings = cameraBindings;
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
    const bindings = this.cameraBindings ?? defaultBindings;
    if (this.boxDrag && !this.measureOn && !this.referenceOn) {
      const add = bindings.find(
        (binding) =>
          binding.context === 'selection' &&
          binding.device === 'mouse' &&
          binding.phase === 'tap' &&
          binding.command.action === 'selectFace' &&
          binding.command.mode === 'toggle' &&
          (binding.platform === undefined ||
            binding.platform === 'all' ||
            binding.platform === this.platform),
      );
      const addKeys =
        add &&
        Object.entries(add.modifiers ?? {})
          .filter(([, on]) => on === true)
          .map(([name]) =>
            name === 'ctrl'
              ? 'Ctrl'
              : name === 'meta'
                ? 'Cmd'
                : name.charAt(0).toUpperCase() + name.slice(1),
          )
          .join(' + ');
      this.show([
        ...(addKeys ? [{ keys: addKeys, text: 'Add to selection' }] : []),
        ...describeBindings(bindings, 'boxSelection', this.platform),
        ...this.extra.values(),
      ]);
      return;
    }
    if (this.measureOn) {
      rows.push(...describeBindings(bindings, 'measure', this.platform));
    } else if (this.referenceOn) {
      rows.push({ keys: 'Point / Axis / Plane', text: 'Choose reference' });
      rows.push(...describeBindings(bindings, 'reference', this.platform));
    } else if (this.selectOnClick) {
      rows.push(...describeBindings(bindings, 'selection', this.platform));
    }
    // Show only camera drags eligible with the current controls and bindings.
    if (this.controlsOn) {
      const seen = new Set<string>();
      for (const binding of bindings) {
        if (
          binding.device !== 'mouse' ||
          binding.phase !== 'drag' ||
          (binding.context ?? 'canvas') !== 'canvas' ||
          !actions[binding.command.action]
        )
          continue;
        const modifiers = {
          shiftKey: binding.modifiers?.shift === true,
          ctrlKey: binding.modifiers?.ctrl === true,
          altKey: binding.modifiers?.alt === true,
          metaKey: binding.modifiers?.meta === true,
        };
        if (
          matchBinding(bindings, {
            device: 'mouse',
            phase: 'drag',
            buttons: binding.buttons ?? 1,
            pointerCount: 1,
            modifiers,
            context: 'canvas',
            platform: this.platform,
            repeat: false,
          }) !== binding
        )
          continue;
        for (const row of describeBindings([binding], 'canvas', this.platform)) {
          if (seen.has(row.keys)) continue;
          seen.add(row.keys);
          rows.push(row);
        }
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
