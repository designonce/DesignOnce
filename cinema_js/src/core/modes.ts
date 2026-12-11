// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type { BoxModes, ModeName, ReferenceModes } from './actions.ts';

/** Persistent options and temporary holds are independent. */
export class ModeState {
  private readonly toggles = new Set<ModeName>();
  private readonly holds = new Set<ModeName>();

  set(mode: ModeName, on: boolean, source: 'held' | 'toggle'): void {
    const state = source === 'held' ? this.holds : this.toggles;
    if (on) state.add(mode);
    else state.delete(mode);
  }

  held(modes: ReadonlySet<ModeName>): void {
    this.holds.clear();
    for (const mode of modes) this.holds.add(mode);
  }

  clearHeld(): void {
    this.holds.clear();
  }

  /** The saved value, without transient keyboard or pointer holds. */
  toggled(mode: ModeName): boolean {
    return this.toggles.has(mode);
  }

  effective(mode: ModeName): boolean {
    const on = this.toggles.has(mode);
    const held = this.holds.has(mode);
    if (mode === 'xraySelect' || mode === 'inclusiveSelect') return on !== held;
    if (mode === 'chain' || mode === 'axis' || mode === 'plane') {
      const active = (name: ModeName): boolean => this.toggles.has(name) || this.holds.has(name);
      if (mode === 'chain') return active('chain') && !active('axis') && !active('plane');
      if (mode === 'axis') return active('axis') && !active('plane');
    }
    return on || held;
  }

  boxModes(): BoxModes {
    return { xray: this.effective('xraySelect'), inclusive: this.effective('inclusiveSelect') };
  }

  referenceModes(): ReferenceModes {
    return {
      chain: this.effective('chain'),
      snap: this.effective('snap'),
      axis: this.effective('axis'),
      plane: this.effective('plane'),
    };
  }
}
