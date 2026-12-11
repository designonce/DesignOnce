// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import type {
  BindingOverrides,
  BindingSpec,
  InputBinding,
  Keys,
  MouseButtons,
  MouseSlot,
  ViewerBindings,
} from '../core/binding-types.ts';
import { compileBindings } from '../core/bindings.ts';
import { invalid } from '../core/errors.ts';
import { defaultBindings } from '../core/schemes.ts';

const mouse = { LEFT: 1, MIDDLE: 4, RIGHT: 2, LEFT_MIDDLE: 5, RIGHT_MIDDLE: 6 } as const;

function copy<T>(value: T): T {
  if (Array.isArray(value)) return Object.freeze(value.map(copy)) as T;
  if (value && typeof value === 'object')
    return Object.freeze(
      Object.fromEntries(Object.entries(value).map(([key, v]) => [key, copy(v)])),
    ) as T;
  return value;
}

function specs(entries: readonly InputBinding[]): readonly BindingSpec[] {
  return copy(
    entries.map(
      ({ id: _id, device: _device, buttons: _buttons, key: _key, platform: _platform, ...spec }) =>
        spec,
    ),
  );
}

/** A stable, checked view of the effective input bindings. */
export function createBindings(
  changed: (effective: readonly InputBinding[]) => void,
): ViewerBindings & {
  prepare(patch?: BindingOverrides): {
    overrides: BindingOverrides;
    effective: readonly InputBinding[];
  };
  install(candidate: { overrides: BindingOverrides; effective: readonly InputBinding[] }): void;
} {
  let overrides: BindingOverrides = {};
  let effective = compileBindings(defaultBindings, overrides);
  let disposed = false;
  const assertLive = () => {
    if (disposed) throw invalid('bindings', 'viewer is disposed');
  };
  const merge = (patch: BindingOverrides): BindingOverrides => ({
    ...overrides,
    ...patch,
    mouseButtons: { ...overrides.mouseButtons, ...patch.mouseButtons },
    keys: { ...overrides.keys, ...patch.keys },
    entries: { ...overrides.entries, ...patch.entries },
  });
  const api = {
    prepare(patch?: BindingOverrides) {
      assertLive();
      if (patch !== undefined) compileBindings(defaultBindings, patch);
      const proposed = patch === undefined ? overrides : merge(patch);
      return { overrides: proposed, effective: compileBindings(defaultBindings, proposed) };
    },
    install(candidate: { overrides: BindingOverrides; effective: readonly InputBinding[] }) {
      assertLive();
      overrides = copy(candidate.overrides);
      effective = candidate.effective;
      changed(effective);
    },
    get effectiveBindings() {
      return effective;
    },
    get mouseButtons(): MouseButtons {
      return Object.fromEntries(
        Object.entries(mouse).map(([slot, mask]) => [
          slot,
          copy(
            overrides.mouseButtons?.[slot as MouseSlot] ??
              (Object.hasOwn(overrides.mouseButtons ?? {}, slot)
                ? null
                : specs(effective.filter((e) => e.device === 'mouse' && e.buttons === mask))),
          ),
        ]),
      ) as MouseButtons;
    },
    set mouseButtons(value: Partial<MouseButtons>) {
      api.set({ mouseButtons: value });
    },
    get keys(): Keys {
      const keys = new Set([
        ...effective.flatMap((e) =>
          e.device === 'keyboard' && e.key !== undefined ? [e.key] : [],
        ),
        ...Object.keys(overrides.keys ?? {}),
      ]);
      const entries = Object.fromEntries(
        [...keys].map((key) => [
          key,
          copy(
            Object.hasOwn(overrides.keys ?? {}, key)
              ? (overrides.keys?.[key] ?? null)
              : specs(effective.filter((e) => e.device === 'keyboard' && e.key === key)),
          ),
        ]),
      );
      return new Proxy(entries, {
        get(target, key) {
          return typeof key === 'string' && !Object.hasOwn(target, key)
            ? null
            : Reflect.get(target, key);
        },
        set(_target, key, value) {
          if (typeof key !== 'string') return false;
          api.set({ keys: { [key]: value } });
          return true;
        },
      });
    },
    set keys(value: Keys) {
      api.set({ keys: value });
    },
    set(patch: BindingOverrides) {
      api.install(api.prepare(patch));
      return api;
    },
    reset() {
      assertLive();
      api.install({ overrides: {}, effective: compileBindings(defaultBindings, {}) });
      return api;
    },
    dispose() {
      disposed = true;
    },
  };
  const nested = <T extends object>(slots: T): T =>
    new Proxy(slots, {
      set(_target, key, value) {
        if (typeof key !== 'string') return false;
        api.set({ mouseButtons: { [key]: value } });
        return true;
      },
    });
  return new Proxy(api, {
    set(target, key, value, receiver) {
      if (key === 'touches') throw invalid('bindings.touches', 'touch bindings are not supported');
      return Reflect.set(target, key, value, receiver);
    },
    get(target, key, receiver) {
      if (key === 'mouseButtons') return nested(Reflect.get(target, key, receiver));
      return Reflect.get(target, key, receiver);
    },
  });
}
